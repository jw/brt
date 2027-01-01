//! [`ProcessesComponent`]: the main process table (pid, program, command,
//! threads, user, memory, a per-process CPU sparkline, CPU%). Scans `/proc`
//! on a background thread so a slow scan never blocks the UI.

use super::graph::braille_graph;
use super::{border_color, highlighted_key, numbered_title, Component, RowSize};
use crate::action::Action;
use crate::config::{Config, Theme};
use color_eyre::Result;
use humansize::{format_size, FormatSizeOptions, BINARY};
use procfs::process::{all_processes, Process};
use ratatui::layout::{Constraint, Margin, Rect, Size};
use ratatui::prelude::{Alignment, Color, Line, Modifier, Span, Style};
use ratatui::widgets::{
    Block, BorderType, Borders, Cell, Row, Scrollbar, ScrollbarOrientation, ScrollbarState, Table,
    TableState,
};
use ratatui::Frame;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::mpsc::{Receiver as ThreadReceiver, Sender as ThreadSender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tracing::{debug, error, info};
use uzers::get_user_by_uid;

/// Which field the process list is currently sorted by, cycled with
/// [`Action::NextProcessSortColumn`]/[`Action::PreviousProcessSortColumn`]
/// (btop's Left/Right), independent of [`ProcessesComponent::sort_reversed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SortColumn {
    Pid,
    Name,
    Command,
    Threads,
    User,
    Memory,
    #[default]
    Cpu,
}

/// Cycling order for [`SortColumn::next`]/[`SortColumn::previous`],
/// matching the table's own column order left to right.
const SORT_COLUMN_ORDER: [SortColumn; 7] = [
    SortColumn::Pid,
    SortColumn::Name,
    SortColumn::Command,
    SortColumn::Threads,
    SortColumn::User,
    SortColumn::Memory,
    SortColumn::Cpu,
];

impl SortColumn {
    /// The column immediately after this one, wrapping past the last back to the first.
    fn next(self) -> Self {
        let index = SORT_COLUMN_ORDER.iter().position(|&c| c == self).unwrap();
        SORT_COLUMN_ORDER[(index + 1) % SORT_COLUMN_ORDER.len()]
    }

    /// The column immediately before this one, wrapping past the first back to the last.
    fn previous(self) -> Self {
        let index = SORT_COLUMN_ORDER.iter().position(|&c| c == self).unwrap();
        let len = SORT_COLUMN_ORDER.len();
        SORT_COLUMN_ORDER[(index + len - 1) % len]
    }

    /// Lowercase label shown in the border's sort cycler, matching the
    /// table's own column headers ("name" rather than btop's "program").
    fn label(self) -> &'static str {
        match self {
            SortColumn::Pid => "pid",
            SortColumn::Name => "name",
            SortColumn::Command => "command",
            SortColumn::Threads => "threads",
            SortColumn::User => "user",
            SortColumn::Memory => "memory",
            SortColumn::Cpu => "cpu",
        }
    }
}

/// One process snapshot, as read from `/proc/<pid>` at a point in time.
#[derive(Default, Clone, Debug)]
pub struct BrtProcess {
    pub pid: i32,
    pub program: String,
    pub command: String,
    pub number_of_threads: i64,
    pub user: String,
    pub resident_memory: u64,
    pub cpu: f64,
    pub cpu_ticks: u64,
}

/// Resolves a process's owning user name, or `"<unknown>"` if the uid can't be resolved.
fn get_uid_as_string(process: &Process) -> String {
    match process.uid() {
        Ok(uid) => {
            if let Some(user) = get_user_by_uid(uid) {
                if let Some(user) = user.name().to_str() {
                    user.to_string()
                } else {
                    "<unknown>".to_string()
                }
            } else {
                "<unknown>".to_string()
            }
        }
        Err(_) => "<unknown>".to_string(),
    }
}

impl TryFrom<Process> for BrtProcess {
    type Error = ();
    /// Builds a [`BrtProcess`] from a live `/proc` entry; fails if its `stat` file can't be read (e.g. the process exited mid-scan).
    fn try_from(process: Process) -> Result<Self, Self::Error> {
        if let Ok(stat) = process.stat() {
            Ok(Self {
                pid: stat.pid,
                program: stat.comm,
                command: get_cmdline_as_string(&process),
                number_of_threads: stat.num_threads,
                user: get_uid_as_string(&process),
                resident_memory: get_memory(&process),
                cpu: 0.0,
                cpu_ticks: stat.utime + stat.stime,
            })
        } else {
            Err(())
        }
    }
}

/// Reads a process's resident memory, in bytes; 0 if unreadable.
pub fn get_memory(process: &Process) -> u64 {
    if let Ok(statm) = process.statm() {
        let page_size = procfs::page_size();
        statm.resident * page_size
    } else {
        0
    }
}

/// Reads a process's full command line, joined with spaces; `"<zombie>"` if unreadable.
fn get_cmdline_as_string(process: &Process) -> String {
    if let Ok(cmdline) = process.cmdline() {
        cmdline.join(" ")
    } else {
        "<zombie>".to_string()
    }
}

/// Orders two processes by `column`, descending (biggest/first-in-alphabet
/// last), matching btop's own descending-by-default convention;
/// [`ProcessesComponent::sort_reversed`] flips the final result afterward.
fn compare_processes(a: &BrtProcess, b: &BrtProcess, column: SortColumn) -> std::cmp::Ordering {
    match column {
        SortColumn::Pid => b.pid.cmp(&a.pid),
        SortColumn::Name => b.program.cmp(&a.program),
        SortColumn::Command => b.command.cmp(&a.command),
        SortColumn::Threads => b.number_of_threads.cmp(&a.number_of_threads),
        SortColumn::User => b.user.cmp(&a.user),
        SortColumn::Memory => b.resident_memory.cmp(&a.resident_memory),
        SortColumn::Cpu => b
            .cpu
            .partial_cmp(&a.cpu)
            .unwrap_or(std::cmp::Ordering::Equal),
    }
}

/// Case-insensitive substring match against pid (as decimal digits),
/// program, full command line, or user — matching btop's process filter.
/// An empty filter matches every process.
fn process_matches_filter(process: &BrtProcess, filter_lower: &str) -> bool {
    if filter_lower.is_empty() {
        return true;
    }
    process.pid.to_string().contains(filter_lower)
        || process.program.to_lowercase().contains(filter_lower)
        || process.command.to_lowercase().contains(filter_lower)
        || process.user.to_lowercase().contains(filter_lower)
}

/// Computes one process's CPU usage, as a percentage, between two tick samples.
///
/// `delta_ticks` only ever advances in whole kernel-tick units, but
/// `elapsed` is a continuous wall-clock duration that's essentially
/// never an exact multiple of one tick. Dividing a quantized numerator
/// by a continuous denominator systematically undershoots — a process
/// fully busy for the whole window still shows just under 100% (see
/// issue #65). Rounding elapsed to the nearest whole tick puts both
/// sides of the ratio in the same unit, so a genuinely fully-busy
/// window reaches exactly 100%.
fn cpu_percentage(
    previous_ticks: u64,
    current_ticks: u64,
    elapsed: Duration,
    ticks_per_second: u64,
) -> f64 {
    if elapsed.is_zero() {
        return 0.0;
    }
    let delta_ticks = current_ticks.saturating_sub(previous_ticks);
    let elapsed_ticks = (elapsed.as_secs_f64() * ticks_per_second as f64).round();
    if elapsed_ticks <= 0.0 {
        return 0.0;
    }
    delta_ticks as f64 / elapsed_ticks * 100.0
}

/// How long each pid's CPU% anchor window lasts before re-anchoring.
///
/// `cpu_percentage()`'s resolution is ~100% / (ticks_per_second * window): at
/// the ~200ms Action::Update cadence that's only ~20 ticks of window, so
/// readings could only ever land on multiples of ~5%. Comparing each
/// process against a periodically-refreshed anchor (cpu_window_anchor
/// below) instead of the immediately-previous sample widens that window to
/// this duration, trading a little responsiveness for much finer steps.
const CPU_WINDOW: Duration = Duration::from_secs(1);

/// How many per-pid CPU history samples to keep, for the sparkline graph.
///
/// ~10s of trend at one sample per second (see the history-recording code
/// in Action::Update, gated on cpu_window_anchor's CPU_WINDOW rollover),
/// rendered as half as many Braille characters (two samples per character,
/// see cpu_graph) — issue #66.
const CPU_HISTORY_LEN: usize = 10;

/// Renders the process table, scanning `/proc` on a background thread.
#[derive(Default)]
pub struct ProcessesComponent {
    /// The latest scanned snapshot, as shown in the table.
    processes: Vec<BrtProcess>,
    /// Per-pid CPU% history, capped at [`CPU_HISTORY_LEN`], for the sparkline graph.
    cpu_history: HashMap<i32, VecDeque<f64>>,
    /// Per-pid (ticks at the start of this pid's current window, elapsed since then).
    cpu_window_anchor: HashMap<i32, (u64, Duration)>,
    scrollbar_state: ScrollbarState,
    state: TableState,
    /// Visible row count, set in `draw`; used by `Action::PageUp`/`PageDown`.
    height: i64,
    /// Receives snapshots from `processes_thread`.
    rx: Option<ThreadReceiver<Vec<BrtProcess>>>,
    /// Shared with `processes_thread`; kept in step with the user's
    /// configured update interval via Action::UpdateIntervalChanged, so the
    /// scan rate never drifts from `initial_scan_interval_ms` once the
    /// user changes it (--update-rate, or the +/- keys).
    scan_interval_ms: Option<Arc<AtomicU64>>,
    /// `config.config.update_ms`, read in `register_config_handler` ahead of
    /// `init` so the scan thread can be seeded with it from the start.
    initial_scan_interval_ms: u64,
    /// Flips the current sort column's descending default to ascending;
    /// toggled by [`Action::ToggleProcessSortOrder`].
    sort_reversed: bool,
    /// Which field the list is currently sorted by; cycled by
    /// [`Action::NextProcessSortColumn`]/[`Action::PreviousProcessSortColumn`].
    sort_column: SortColumn,
    /// Whether this is the row currently picked up in move mode.
    is_picked: bool,
    /// Border color to use while picked; `None` until `register_config_handler` runs.
    highlight_color: Option<Color>,
    /// This panel's border/highlight/kill-confirm colors;
    /// [`Theme::default()`] until `register_config_handler` runs.
    theme: Theme,
    /// Whether the filter text is currently being edited (`f`/Enter/Esc);
    /// [`Action::FilterInput`]/[`Action::FilterBackspace`] only act while this is set.
    filtering: bool,
    /// Case-insensitive substring to narrow the list down to (pid/program/
    /// command/user); narrows nothing while empty. Kept across
    /// [`Action::ConfirmFilter`], cleared by [`Action::CancelFilter`].
    filter_text: String,
}

/// This panel's number, matching its title's superscript digit ("⁵proc")
/// and the key that toggles/picks it up.
const NUMBER: u8 = 5;

impl ProcessesComponent {
    /// Moves the selected row by `steps`, wrapping around at either end of the list.
    pub fn jump(&mut self, steps: i64) {
        if self.processes.is_empty() {
            return;
        }
        let location = self.state.selected().unwrap_or(0) as i64;
        let length = self.processes.len() as i64;
        let mut index = location + steps;
        while index < 0 {
            index += length;
        }
        let new_location = (index % length) as usize;
        debug!("Jumped {steps} steps from row {location} to row {new_location} of {length}");
        self.state.select(Some(new_location));
        self.scrollbar_state = self.scrollbar_state.position(new_location);
    }

    /// Appends one CPU% sample for `pid`, dropping the oldest once past [`CPU_HISTORY_LEN`].
    fn record_cpu_history(&mut self, pid: i32, cpu: f64) {
        let history = self.cpu_history.entry(pid).or_default();
        history.push_back(cpu);
        if history.len() > CPU_HISTORY_LEN {
            history.pop_front();
        }
    }
}

/// The border's "reverse" toggle label (btop shows one next to its own
/// sort cycler): its `r` hotkey in red like any other
/// [`highlighted_key`], the rest in the same default style as the sort
/// cycler text next to it, bolded while active — matching how btop bolds
/// its own toggle buttons (e.g. "per-core") only when they're on.
fn reverse_indicator(reversed: bool) -> Line<'static> {
    let mut spans = highlighted_key("reverse");
    if reversed {
        for span in &mut spans {
            span.style = span.style.add_modifier(Modifier::BOLD);
        }
    }
    Line::from(spans).alignment(Alignment::Right)
}

/// The border's "filter" toggle (shown beside the "proc" label on the top
/// border): its `f` hotkey in red like any other [`highlighted_key`] (same
/// red as `reverse_indicator`'s `r`); while editing, shows the typed text
/// with a trailing block cursor; once confirmed and non-empty, shows the
/// text bold with no cursor, matching `reverse_indicator`'s
/// bold-while-active convention.
fn filter_indicator(filtering: bool, filter_text: &str) -> Line<'static> {
    let mut spans = highlighted_key("filter");
    if filtering {
        spans.push(Span::raw(format!(": {filter_text}█")));
    } else if !filter_text.is_empty() {
        spans.push(Span::raw(format!(": {filter_text}")));
        for span in &mut spans {
            span.style = span.style.add_modifier(Modifier::BOLD);
        }
    }
    Line::from(spans)
}

/// Formats one process as a table row: pid, program, command, threads, user, memory, CPU sparkline, CPU%.
pub fn create_row<'a>(process: &BrtProcess, cpu_history: &VecDeque<f64>, theme: &Theme) -> Row<'a> {
    let special_style = Style::default().fg(theme.proc_misc);

    let humansize_options: FormatSizeOptions = FormatSizeOptions::from(BINARY)
        .space_after_value(false)
        .decimal_places(1)
        .decimal_zeroes(0);

    Row::new([
        Cell::new(Line::from(process.pid.to_string()).alignment(Alignment::Right)),
        Cell::new(process.program.to_string()).style(special_style),
        Cell::new(process.command.to_string()),
        Cell::new(
            Line::from(process.number_of_threads.to_string())
                .alignment(Alignment::Right)
                .style(special_style),
        ),
        Cell::new(Line::from(process.user.to_string())),
        Cell::new(
            Line::from(format_size(process.resident_memory, humansize_options))
                .style(special_style)
                .alignment(Alignment::Right),
        ),
        Cell::new(
            // Right-aligned so the newest sample (always the graph's last
            // character) stays flush against the column's right edge even
            // before history fills up, instead of a short string sitting
            // flush left with blank trailing space. Colored per-character
            // by braille_graph itself (grey/green/red by load), not by
            // special_style.
            Line::from(braille_graph(
                &cpu_history.iter().copied().collect::<Vec<_>>(),
                theme,
            ))
            .alignment(Alignment::Right),
        ),
        Cell::new(
            Line::from(format!("{:.1}", process.cpu))
                .style(special_style)
                .alignment(Alignment::Right),
        ),
    ])
}

/// Builds one table row per process, pairing each with its own CPU history.
pub fn create_rows<'a>(
    processes: &Vec<BrtProcess>,
    cpu_history: &HashMap<i32, VecDeque<f64>>,
    theme: &Theme,
) -> Vec<Row<'a>> {
    let empty_history = VecDeque::new();
    let mut rows = Vec::new();
    for process in processes {
        let history = cpu_history.get(&process.pid).unwrap_or(&empty_history);
        let row = create_row(process, history, theme);
        rows.push(row);
    }
    rows
}

/// Scans every process under `/proc` into a [`BrtProcess`] list.
///
/// `None` means this scan failed (e.g. /proc briefly unreadable); the
/// caller should just skip this cycle rather than crash or wipe out the
/// last known process list.
pub fn get_all_processes() -> Option<Vec<BrtProcess>> {
    let entries = match all_processes() {
        Ok(entries) => entries,
        Err(err) => {
            error!("Failed to list processes: {err:?}");
            return None;
        }
    };
    let mut processes = Vec::new();
    for p in entries.flatten() {
        if let Ok(process) = BrtProcess::try_from(p) {
            processes.push(process);
        }
    }
    Some(processes)
}

/// Loops forever on a background thread: scan, send, sleep for `scan_interval_ms`.
fn processes_thread(thread_tx: ThreadSender<Vec<BrtProcess>>, scan_interval_ms: Arc<AtomicU64>) {
    loop {
        if let Some(processes) = get_all_processes() {
            if thread_tx.send(processes).is_err() {
                break;
            }
        }
        thread::sleep(Duration::from_millis(
            scan_interval_ms.load(Ordering::Relaxed),
        ));
    }
}

impl Component for ProcessesComponent {
    /// Reads [`crate::config::AppConfig::move_highlight_color`], used for
    /// this panel's border while it's picked up in move mode, and
    /// [`crate::config::AppConfig::update_ms`], used to seed the scan
    /// thread's interval in `init`.
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        self.highlight_color = Some(config.config.move_highlight_color);
        self.initial_scan_interval_ms = config.config.update_ms;
        self.theme = config.theme;
        Ok(())
    }

    /// Spawns the background scan thread and wires up its channel and shared scan interval.
    fn init(&mut self, _area: Size) -> Result<()> {
        let (thread_tx, thread_rx) = std_mpsc::channel();
        self.rx = Some(thread_rx);
        let scan_interval_ms = Arc::new(AtomicU64::new(self.initial_scan_interval_ms));
        self.scan_interval_ms = Some(scan_interval_ms.clone());

        let _ = thread::spawn(move || {
            processes_thread(thread_tx, scan_interval_ms);
        });
        info!("Started the process-scan background thread");
        Ok(())
    }

    /// Handles navigation, retargets the scan interval, and on
    /// `Action::Update` drains the scan thread's channel, recomputes CPU%
    /// per process, records history on window rollover, and prunes exited pids.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Tick => {
                // add any logic here that should run on every tick
            }
            Action::Render => {
                // add any logic here that should run on every render
            }
            Action::Up => self.jump(-1),
            Action::Down => self.jump(1),
            Action::PageUp => self.jump(-self.height),
            Action::PageDown => self.jump(self.height),
            Action::UpdateIntervalChanged(ms) => {
                if let Some(scan_interval_ms) = &self.scan_interval_ms {
                    scan_interval_ms.store(ms, Ordering::Relaxed);
                }
            }
            Action::ToggleProcessSortOrder => self.sort_reversed = !self.sort_reversed,
            Action::NextProcessSortColumn => self.sort_column = self.sort_column.next(),
            Action::PreviousProcessSortColumn => self.sort_column = self.sort_column.previous(),
            Action::PickComponent(number) => self.is_picked = number == NUMBER,
            Action::ExitMoveMode | Action::CancelMoveMode => self.is_picked = false,
            Action::EnterFilterMode => self.filtering = true,
            Action::ConfirmFilter => self.filtering = false,
            Action::CancelFilter => {
                self.filtering = false;
                self.filter_text.clear();
            }
            Action::FilterInput(c) if self.filtering => self.filter_text.push(c),
            Action::FilterBackspace if self.filtering => {
                self.filter_text.pop();
            }
            Action::Update(since) => {
                if let Some(rx) = self.rx.as_mut() {
                    let mut latest: Option<Vec<BrtProcess>> = None;
                    #[allow(clippy::while_let_loop)]
                    loop {
                        match rx.try_recv() {
                            Ok(v) => latest = Some(v),
                            Err(_) => break,
                        }
                    }
                    if let Some(mut processes) = latest {
                        // Known simplification: a pid reused within one tick window would
                        // be (wrongly) matched to the exited process's ticks.
                        let elapsed = Duration::from_millis(since as u64);
                        let ticks_per_second = procfs::ticks_per_second();
                        for process in &mut processes {
                            match self.cpu_window_anchor.get_mut(&process.pid) {
                                Some((anchor_ticks, anchor_elapsed)) => {
                                    *anchor_elapsed += elapsed;
                                    process.cpu = cpu_percentage(
                                        *anchor_ticks,
                                        process.cpu_ticks,
                                        *anchor_elapsed,
                                        ticks_per_second,
                                    );
                                    if *anchor_elapsed >= CPU_WINDOW {
                                        *anchor_ticks = process.cpu_ticks;
                                        *anchor_elapsed = Duration::ZERO;
                                        // The window rolling over is also our
                                        // once-per-second cadence for the history
                                        // graph (see issue #66) — the Cpu% figure
                                        // itself keeps refreshing every tick above.
                                        self.record_cpu_history(process.pid, process.cpu);
                                    }
                                }
                                None => {
                                    // First time seeing this pid: nothing to compare against
                                    // yet, so it starts its own window from here.
                                    self.cpu_window_anchor
                                        .insert(process.pid, (process.cpu_ticks, Duration::ZERO));
                                }
                            }
                        }
                        let live_pids: HashSet<i32> =
                            processes.iter().map(|process| process.pid).collect();
                        self.cpu_history.retain(|pid, _| live_pids.contains(pid));
                        self.cpu_window_anchor
                            .retain(|pid, _| live_pids.contains(pid));
                        let filter_lower = self.filter_text.to_lowercase();
                        processes.retain(|p| process_matches_filter(p, &filter_lower));
                        processes.sort_by(|a, b| compare_processes(a, b, self.sort_column));
                        if self.sort_reversed {
                            processes.reverse();
                        }
                        self.processes = processes;
                        debug!("Updated {} processes", self.processes.len());
                        self.scrollbar_state =
                            self.scrollbar_state.content_length(self.processes.len());
                        match self.state.selected() {
                            None if !self.processes.is_empty() => self.state.select(Some(0)),
                            Some(selected) if selected >= self.processes.len() => {
                                self.state.select(if self.processes.is_empty() {
                                    None
                                } else {
                                    Some(self.processes.len() - 1)
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(None)
    }

    /// Renders the bordered "proc" table, with a right-hand scrollbar.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        // used by the PageUp and PageDown action; 2 border rows + 1
        // header row = 3 rows of overhead, matching row_size()'s own
        // documented 3-row minimum (issue #122).
        self.height = area.height.saturating_sub(3) as i64;

        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(Some("↑"))
            .end_symbol(Some("↓"))
            .track_symbol(Some(" "))
            .style(Color::White);

        let selected_row_style = Style::default()
            .bg(self.theme.kill_confirm_bg)
            .add_modifier(Modifier::BOLD);

        let header = [
            Cell::new(Line::from("Pid:").alignment(Alignment::Right)),
            Cell::new("Program:"),
            Cell::new("Command:"),
            Cell::new(Line::from("Threads:").alignment(Alignment::Right)),
            Cell::new("User:"),
            Cell::new("MemB"),
            Cell::new("Graph"),
            Cell::new("Cpu%"),
        ]
        .iter()
        .cloned()
        .collect::<Row>()
        .height(1)
        .style(
            Style::default()
                .add_modifier(Modifier::BOLD)
                .fg(Color::White),
        );

        let rows = create_rows(&self.processes, &self.cpu_history, &self.theme);
        let processes = self.processes.len();
        let process = format!("{}/{}", self.state.selected().unwrap_or(0) + 1, processes);

        let mut left_title_spans = numbered_title(NUMBER, "proc").spans;
        left_title_spans.push(Span::raw(" "));
        left_title_spans.extend(filter_indicator(self.filtering, &self.filter_text).spans);

        let block = Block::default()
            .title_top(Line::from(left_title_spans).alignment(Alignment::Left))
            .title_top(reverse_indicator(self.sort_reversed))
            .title_top(
                Line::raw(format!(" ← {} → ", self.sort_column.label()))
                    .alignment(Alignment::Right),
            )
            .title_bottom(Line::from(process.to_string()).alignment(Alignment::Right))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(border_color(
                self.is_picked,
                self.highlight_color,
                self.theme.proc_box,
            )))
            .border_type(BorderType::Rounded);

        let widths = [
            Constraint::Percentage(5),
            Constraint::Percentage(15),
            Constraint::Fill(1),
            Constraint::Percentage(5),
            Constraint::Percentage(5),
            Constraint::Length(7),
            Constraint::Length(5),
            Constraint::Length(5),
        ];

        let table = Table::new(rows, widths)
            .block(block)
            .header(header)
            .row_highlight_style(selected_row_style);

        frame.render_stateful_widget(table, area, &mut self.state);
        // horizontal: 0 keeps the scrollbar's right edge on the border
        // column itself, not one column further in — inset by 1 here
        // landed it on top of the table's last real column (Cpu%),
        // silently eating each row's last character (see issue #67).
        frame.render_stateful_widget(
            scrollbar,
            area.inner(Margin {
                vertical: 1,
                horizontal: 0,
            }),
            &mut self.scrollbar_state,
        );

        Ok(())
    }

    /// Always claims all remaining vertical space (percent: 100), with a 3-row minimum.
    fn row_size(&self) -> RowSize {
        RowSize {
            min: 3,
            max: None,
            percent: 100,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn next_sort_column_cycles_through_every_column_in_order() {
        assert_eq!(SortColumn::Pid.next(), SortColumn::Name);
        assert_eq!(SortColumn::Name.next(), SortColumn::Command);
        assert_eq!(SortColumn::Command.next(), SortColumn::Threads);
        assert_eq!(SortColumn::Threads.next(), SortColumn::User);
        assert_eq!(SortColumn::User.next(), SortColumn::Memory);
        assert_eq!(SortColumn::Memory.next(), SortColumn::Cpu);
    }

    #[test]
    fn next_sort_column_wraps_from_the_last_column_to_the_first() {
        assert_eq!(SortColumn::Cpu.next(), SortColumn::Pid);
    }

    #[test]
    fn previous_sort_column_wraps_from_the_first_column_to_the_last() {
        assert_eq!(SortColumn::Pid.previous(), SortColumn::Cpu);
    }

    #[test]
    fn previous_sort_column_undoes_next_sort_column() {
        assert_eq!(SortColumn::Memory.next().previous(), SortColumn::Memory);
    }

    fn process(
        pid: i32,
        program: &str,
        command: &str,
        threads: i64,
        user: &str,
        memory: u64,
        cpu: f64,
    ) -> BrtProcess {
        BrtProcess {
            pid,
            program: program.to_string(),
            command: command.to_string(),
            number_of_threads: threads,
            user: user.to_string(),
            resident_memory: memory,
            cpu,
            cpu_ticks: 0,
        }
    }

    #[test]
    fn compare_processes_by_pid_sorts_descending() {
        let low = process(1, "a", "a", 1, "a", 1, 1.0);
        let high = process(2, "a", "a", 1, "a", 1, 1.0);

        assert_eq!(
            compare_processes(&high, &low, SortColumn::Pid),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn compare_processes_by_name_sorts_descending() {
        let a = process(1, "aaa", "x", 1, "x", 1, 1.0);
        let b = process(2, "bbb", "x", 1, "x", 1, 1.0);

        assert_eq!(
            compare_processes(&b, &a, SortColumn::Name),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn compare_processes_by_command_sorts_descending() {
        let a = process(1, "x", "aaa", 1, "x", 1, 1.0);
        let b = process(2, "x", "bbb", 1, "x", 1, 1.0);

        assert_eq!(
            compare_processes(&b, &a, SortColumn::Command),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn compare_processes_by_threads_sorts_descending() {
        let low = process(1, "x", "x", 1, "x", 1, 1.0);
        let high = process(2, "x", "x", 9, "x", 1, 1.0);

        assert_eq!(
            compare_processes(&high, &low, SortColumn::Threads),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn compare_processes_by_user_sorts_descending() {
        let a = process(1, "x", "x", 1, "aaa", 1, 1.0);
        let b = process(2, "x", "x", 1, "bbb", 1, 1.0);

        assert_eq!(
            compare_processes(&b, &a, SortColumn::User),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn compare_processes_by_memory_sorts_descending() {
        let low = process(1, "x", "x", 1, "x", 100, 1.0);
        let high = process(2, "x", "x", 1, "x", 900, 1.0);

        assert_eq!(
            compare_processes(&high, &low, SortColumn::Memory),
            std::cmp::Ordering::Less
        );
    }

    #[test]
    fn process_matches_filter_matches_a_pid_substring() {
        let p = process(12345, "x", "x", 1, "x", 1, 1.0);

        assert!(process_matches_filter(&p, "234"));
    }

    #[test]
    fn process_matches_filter_matches_a_program_substring_case_insensitively() {
        let p = process(1, "Firefox", "x", 1, "x", 1, 1.0);

        assert!(process_matches_filter(&p, "refo"));
    }

    #[test]
    fn process_matches_filter_matches_a_command_substring() {
        let p = process(1, "x", "/usr/bin/sleep 300", 1, "x", 1, 1.0);

        assert!(process_matches_filter(&p, "sleep"));
    }

    #[test]
    fn process_matches_filter_matches_a_user_substring() {
        let p = process(1, "x", "x", 1, "root", 1, 1.0);

        assert!(process_matches_filter(&p, "roo"));
    }

    #[test]
    fn process_matches_filter_matches_everything_when_the_filter_is_empty() {
        let p = process(1, "x", "x", 1, "x", 1, 1.0);

        assert!(process_matches_filter(&p, ""));
    }

    #[test]
    fn process_matches_filter_rejects_a_process_with_no_matching_field() {
        let p = process(1, "x", "x", 1, "x", 1, 1.0);

        assert!(!process_matches_filter(&p, "nomatch"));
    }

    #[test]
    fn compare_processes_by_cpu_sorts_descending() {
        let low = process(1, "x", "x", 1, "x", 1, 1.0);
        let high = process(2, "x", "x", 1, "x", 1, 9.0);

        assert_eq!(
            compare_processes(&high, &low, SortColumn::Cpu),
            std::cmp::Ordering::Less
        );
    }

    fn component_with_processes(count: usize, selected: usize) -> ProcessesComponent {
        let mut state = TableState::default();
        state.select(Some(selected));
        ProcessesComponent {
            processes: vec![BrtProcess::default(); count],
            state,
            ..Default::default()
        }
    }

    #[test]
    fn picking_component_5_picks_up_this_processes_panel() {
        let mut component = ProcessesComponent::default();

        component.update(Action::PickComponent(5)).unwrap();

        assert!(component.is_picked);
    }

    #[test]
    fn picking_a_different_number_does_not_pick_up_this_processes_panel() {
        let mut component = ProcessesComponent::default();

        component.update(Action::PickComponent(1)).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn exiting_move_mode_drops_this_processes_panel() {
        let mut component = ProcessesComponent::default();
        component.update(Action::PickComponent(5)).unwrap();

        component.update(Action::ExitMoveMode).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn canceling_move_mode_drops_this_processes_panel() {
        let mut component = ProcessesComponent::default();
        component.update(Action::PickComponent(5)).unwrap();

        component.update(Action::CancelMoveMode).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn register_config_handler_stores_the_move_highlight_color() {
        use crate::config::{AppConfig, Config};
        let mut component = ProcessesComponent::default();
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
    fn register_config_handler_stores_the_update_ms_as_the_initial_scan_interval() {
        use crate::config::{AppConfig, Config};
        let mut component = ProcessesComponent::default();

        component
            .register_config_handler(Config {
                config: AppConfig {
                    update_ms: 2500,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();

        assert_eq!(component.initial_scan_interval_ms, 2500);
    }

    #[test]
    fn draw_sets_height_to_the_actual_number_of_visible_data_rows() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        // 2 border rows + 1 header row = 3 rows of overhead, matching
        // row_size()'s own documented 3-row minimum — not 4 (issue #122).
        assert_eq!(component.height, 7);
    }

    #[test]
    fn draw_borders_in_the_highlight_color_when_picked() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent {
            is_picked: true,
            highlight_color: Some(Color::Red),
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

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

        let mut component = ProcessesComponent {
            theme: Theme {
                proc_box: Color::Rgb(0x80, 0x52, 0x52),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let corner = terminal.backend().buffer().cell((0, 0)).unwrap();
        assert_eq!(corner.fg, Color::Rgb(0x80, 0x52, 0x52));
    }

    fn top_border_text(terminal: &Terminal<TestBackend>, width: u16) -> String {
        (0..width)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect()
    }

    /// The cell (column) index of `needle`'s first character in `text`, not
    /// `str::find`'s byte offset — the border mixes single-byte ASCII with
    /// multi-byte glyphs (`⁴`, `←`, `→`), where byte and cell index diverge.
    fn find_cell_index(text: &str, needle: &str) -> Option<u16> {
        let chars: Vec<char> = text.chars().collect();
        let needle: Vec<char> = needle.chars().collect();
        chars
            .windows(needle.len())
            .position(|window| window == needle.as_slice())
            .map(|i| i as u16)
    }

    #[test]
    fn draw_shows_the_default_cpu_sort_in_the_top_right_of_the_border() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        assert!(top_border_text(&terminal, 40).contains("← cpu →"));
    }

    #[test]
    fn draw_shows_the_cycled_sort_column_in_the_border() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        component.update(Action::PreviousProcessSortColumn).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        assert!(top_border_text(&terminal, 40).contains("← memory →"));
    }

    #[test]
    fn draw_renders_the_reverse_labels_r_in_red_like_other_hotkeys() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let text = top_border_text(&terminal, 40);
        let start =
            find_cell_index(&text, "reverse").expect("reverse label should be in the border");
        let cell = terminal.backend().buffer().cell((start, 0)).unwrap();
        assert_eq!(cell.fg, Color::Red);
        assert!(
            !cell.modifier.contains(Modifier::BOLD),
            "reverse should not be bold while sort_reversed is false"
        );
    }

    #[test]
    fn draw_renders_the_reverse_label_bold_once_sort_is_reversed() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        component.update(Action::ToggleProcessSortOrder).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let text = top_border_text(&terminal, 40);
        let start =
            find_cell_index(&text, "reverse").expect("reverse label should be in the border");
        let cell = terminal.backend().buffer().cell((start, 0)).unwrap();
        assert!(cell.modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn draw_renders_reverses_rest_in_the_same_style_as_the_sort_cycler() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let text = top_border_text(&terminal, 40);
        let r = find_cell_index(&text, "reverse").expect("reverse label should be in the border");
        let cpu = find_cell_index(&text, "cpu").expect("the sort cycler should be in the border");
        let rest_of_reverse = terminal.backend().buffer().cell((r + 1, 0)).unwrap();
        let cpu_cell = terminal.backend().buffer().cell((cpu, 0)).unwrap();
        assert_eq!(rest_of_reverse.fg, cpu_cell.fg);
    }

    #[test]
    fn draw_renders_the_filters_f_in_the_same_red_as_the_reverse_labels_r() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let top = top_border_text(&terminal, 40);
        let r = find_cell_index(&top, "reverse").expect("reverse label should be in the border");
        let r_fg = terminal.backend().buffer().cell((r, 0)).unwrap().fg;

        let f = find_cell_index(&top, "filter").expect("filter label should be in the border");
        let f_cell = terminal.backend().buffer().cell((f, 0)).unwrap();

        assert_eq!(f_cell.fg, r_fg);
    }

    #[test]
    fn draw_renders_the_filter_beside_the_proc_label() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let top = top_border_text(&terminal, 40);
        let proc = find_cell_index(&top, "proc").expect("proc label should be in the border");
        let f = find_cell_index(&top, "filter").expect("filter label should be in the border");

        assert!(
            f > proc,
            "expected \"filter\" right beside (after) \"proc\" at the top, got {top:?}"
        );
    }

    #[test]
    fn draw_renders_the_filter_text_with_a_cursor_while_editing() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        component.update(Action::EnterFilterMode).unwrap();
        component.update(Action::FilterInput('x')).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let top = top_border_text(&terminal, 40);
        assert!(
            top.contains("filter: x█"),
            "expected the typed text with a trailing cursor, got {top:?}"
        );
    }

    #[test]
    fn draw_renders_the_confirmed_filter_bold_without_a_cursor() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        component.update(Action::EnterFilterMode).unwrap();
        component.update(Action::FilterInput('x')).unwrap();
        component.update(Action::ConfirmFilter).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let top = top_border_text(&terminal, 40);
        assert!(
            top.contains("filter: x"),
            "expected the confirmed filter text, got {top:?}"
        );
        assert!(
            !top.contains('█'),
            "expected no cursor once editing is confirmed"
        );
        let f = find_cell_index(&top, "filter").expect("filter label should be in the border");
        let f_cell = terminal.backend().buffer().cell((f, 0)).unwrap();
        assert!(
            f_cell.modifier.contains(Modifier::BOLD),
            "expected the filter label bold once confirmed and non-empty"
        );
    }

    #[test]
    fn draw_pads_the_sort_cycler_with_a_space_before_and_after_the_arrows() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = ProcessesComponent::default();
        let mut terminal = Terminal::new(TestBackend::new(40, 5)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let text = top_border_text(&terminal, 40);
        let chars: Vec<char> = text.chars().collect();
        let left =
            find_cell_index(&text, "←").expect("left arrow should be in the border") as usize;
        let right =
            find_cell_index(&text, "→").expect("right arrow should be in the border") as usize;
        assert_eq!(
            chars[left - 1],
            ' ',
            "expected a space before the left arrow"
        );
        assert_eq!(
            chars[right + 1],
            ' ',
            "expected a space after the right arrow"
        );
    }

    #[test]
    fn graph_column_stays_flush_right_before_history_fills_up() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        // Only 4 of the column's 10-sample capacity filled in, rendering
        // as 2 Braille characters in a 5-character-wide column.
        let graph = braille_graph(&[10.0, 20.0, 30.0, 40.0], &Theme::default());
        assert_eq!(graph.len(), 2);
        let graph_text: String = graph.iter().map(|span| span.content.as_ref()).collect();

        let mut terminal = Terminal::new(TestBackend::new(5, 1)).unwrap();
        terminal
            .draw(|frame| {
                let cell = Cell::new(Line::from(graph.clone()).alignment(Alignment::Right));
                let table = Table::new([Row::new([cell])], [Constraint::Length(5)]);
                frame.render_widget(table, frame.area());
            })
            .unwrap();

        let rendered: String = (0..5)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect();
        assert_eq!(
            rendered,
            format!("   {graph_text}"),
            "the short graph should sit flush against the right edge, not the left"
        );
    }

    #[test]
    fn jump_on_empty_process_list_does_not_panic() {
        let mut component = ProcessesComponent::default();

        component.jump(1);

        assert_eq!(
            component.state.selected(),
            None,
            "no row should become selected when there are no processes"
        );
    }

    #[test]
    fn jump_forward_past_the_last_row_wraps_to_the_first() {
        let mut component = component_with_processes(3, 2);

        component.jump(1);

        assert_eq!(component.state.selected(), Some(0));
    }

    #[test]
    fn jump_backward_past_the_first_row_wraps_to_the_last() {
        let mut component = component_with_processes(3, 0);

        component.jump(-1);

        assert_eq!(component.state.selected(), Some(2));
    }

    #[test]
    fn cpu_percentage_is_zero_when_no_time_has_elapsed() {
        let percentage = cpu_percentage(0, 100, Duration::ZERO, 100);

        assert_eq!(percentage, 0.0);
    }

    #[test]
    fn cpu_percentage_is_zero_when_ticks_are_unchanged() {
        let percentage = cpu_percentage(100, 100, Duration::from_secs(1), 100);

        assert_eq!(percentage, 0.0);
    }

    #[test]
    fn cpu_percentage_of_a_fully_busy_core() {
        let percentage = cpu_percentage(0, 100, Duration::from_secs(1), 100);

        assert_eq!(percentage, 100.0);
    }

    #[test]
    fn cpu_percentage_does_not_panic_when_ticks_go_backward() {
        let percentage = cpu_percentage(100, 50, Duration::from_secs(1), 100);

        assert_eq!(percentage, 0.0);
    }

    #[test]
    fn cpu_percentage_reaches_100_for_a_fully_busy_core_despite_sub_tick_jitter() {
        // 203ms of wall-clock time, 20 whole ticks (10ms each) accumulated:
        // the extra 3ms haven't produced a 21st tick yet, but the core was
        // busy for the entire window. Before rounding elapsed to whole
        // ticks, this undershot to 20 / 100 / 0.203 * 100 ≈ 98.5%.
        let percentage = cpu_percentage(0, 20, Duration::from_millis(203), 100);

        assert_eq!(percentage, 100.0);
    }

    #[test]
    fn cpu_percentage_is_zero_when_elapsed_is_shorter_than_one_tick() {
        let percentage = cpu_percentage(0, 1, Duration::from_millis(3), 100);

        assert_eq!(percentage, 0.0);
    }

    #[test]
    fn record_cpu_history_keeps_only_the_most_recent_samples() {
        let mut component = ProcessesComponent::default();

        for sample in 0..(CPU_HISTORY_LEN + 5) {
            component.record_cpu_history(1, sample as f64);
        }

        let history = &component.cpu_history[&1];
        assert_eq!(history.len(), CPU_HISTORY_LEN);
        assert_eq!(history.front(), Some(&5.0));
        assert_eq!(history.back(), Some(&(CPU_HISTORY_LEN as f64 + 4.0)));
    }

    #[test]
    fn get_all_processes_does_not_log_at_the_default_info_level() {
        let log = crate::logging::LogBuffer::new(50);
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            get_all_processes();
        });

        assert!(
            log.lines().is_empty(),
            "expected a scan to log nothing at the default INFO level, got {:?}",
            log.lines()
        );
    }

    #[test]
    fn jump_does_not_log_at_the_default_info_level() {
        let mut component = component_with_processes(2, 0);
        let log = crate::logging::LogBuffer::new(50);
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            component.jump(1);
        });

        assert!(
            log.lines().is_empty(),
            "expected a jump to log nothing at the default INFO level, got {:?}",
            log.lines()
        );
    }

    #[test]
    fn action_update_logs_at_debug_level_not_info() {
        let log = crate::logging::LogBuffer::new(50);
        let (tx, rx) = std_mpsc::channel();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            ..Default::default()
        };
        tx.send(vec![BrtProcess::default()]).unwrap();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            component.update(Action::Update(0)).unwrap();
        });

        assert!(
            log.lines().is_empty(),
            "expected Action::Update to log nothing at the default INFO level, got {:?}",
            log.lines()
        );
    }

    #[test]
    fn action_update_computes_cpu_percentage_from_the_previous_sample() {
        let (tx, rx) = std_mpsc::channel();
        let ticks_per_second = procfs::ticks_per_second();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            cpu_window_anchor: HashMap::from([(1, (100, Duration::ZERO))]),
            ..Default::default()
        };

        tx.send(vec![BrtProcess {
            pid: 1,
            cpu_ticks: 100 + ticks_per_second,
            ..Default::default()
        }])
        .unwrap();
        component.update(Action::Update(1000)).unwrap();

        assert_eq!(component.processes[0].cpu, 100.0);
    }

    #[test]
    fn action_update_leaves_cpu_percentage_at_zero_for_a_newly_seen_process() {
        let (tx, rx) = std_mpsc::channel();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            ..Default::default()
        };

        tx.send(vec![BrtProcess {
            pid: 42,
            cpu_ticks: 500,
            ..Default::default()
        }])
        .unwrap();
        component.update(Action::Update(1000)).unwrap();

        assert_eq!(component.processes[0].cpu, 0.0);
    }

    #[test]
    fn toggle_process_sort_order_reverses_the_cpu_sort() {
        let (tx, rx) = std_mpsc::channel();
        let ticks_per_second = procfs::ticks_per_second();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            cpu_window_anchor: HashMap::from([
                (1, (0, Duration::ZERO)),
                (2, (0, Duration::ZERO)),
                (3, (0, Duration::ZERO)),
            ]),
            ..Default::default()
        };

        tx.send(vec![
            BrtProcess {
                pid: 1,
                cpu_ticks: ticks_per_second / 10,
                ..Default::default()
            },
            BrtProcess {
                pid: 2,
                cpu_ticks: ticks_per_second / 2,
                ..Default::default()
            },
            BrtProcess {
                pid: 3,
                cpu_ticks: ticks_per_second,
                ..Default::default()
            },
        ])
        .unwrap();
        component.update(Action::Update(1000)).unwrap();

        let pids: Vec<i32> = component.processes.iter().map(|p| p.pid).collect();
        assert_eq!(
            pids,
            vec![3, 2, 1],
            "default sort should be CPU% descending"
        );

        tx.send(vec![
            BrtProcess {
                pid: 1,
                cpu_ticks: ticks_per_second / 10 * 2,
                ..Default::default()
            },
            BrtProcess {
                pid: 2,
                cpu_ticks: ticks_per_second / 2 * 2,
                ..Default::default()
            },
            BrtProcess {
                pid: 3,
                cpu_ticks: ticks_per_second * 2,
                ..Default::default()
            },
        ])
        .unwrap();
        component.update(Action::ToggleProcessSortOrder).unwrap();
        component.update(Action::Update(1000)).unwrap();

        let pids: Vec<i32> = component.processes.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![1, 2, 3], "toggled sort should be CPU% ascending");
    }

    #[test]
    fn cycling_to_the_memory_column_sorts_by_memory_descending() {
        let (tx, rx) = std_mpsc::channel();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            ..Default::default()
        };
        // Cpu -> Pid -> Name -> Command -> Threads -> User -> Memory.
        for _ in 0..6 {
            component.update(Action::NextProcessSortColumn).unwrap();
        }
        assert_eq!(component.sort_column, SortColumn::Memory);

        tx.send(vec![
            process(1, "a", "a", 1, "a", 100, 1.0),
            process(2, "a", "a", 1, "a", 900, 1.0),
            process(3, "a", "a", 1, "a", 500, 1.0),
        ])
        .unwrap();
        component.update(Action::Update(1000)).unwrap();

        let pids: Vec<i32> = component.processes.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![2, 3, 1]);
    }

    #[test]
    fn previous_process_sort_column_cycles_backward() {
        let mut component = ProcessesComponent::default();
        assert_eq!(component.sort_column, SortColumn::Cpu);

        component.update(Action::PreviousProcessSortColumn).unwrap();

        assert_eq!(component.sort_column, SortColumn::Memory);
    }

    #[test]
    fn cpu_window_anchor_accumulates_elapsed_without_resetting_mid_window() {
        let (tx, rx) = std_mpsc::channel();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            cpu_window_anchor: HashMap::from([(1, (0, Duration::ZERO))]),
            ..Default::default()
        };

        tx.send(vec![BrtProcess {
            pid: 1,
            cpu_ticks: 7,
            ..Default::default()
        }])
        .unwrap();
        component.update(Action::Update(300)).unwrap();

        assert_eq!(
            component.cpu_window_anchor[&1],
            (0, Duration::from_millis(300)),
            "anchor ticks should stay put and elapsed should accumulate until CPU_WINDOW is reached"
        );
        assert!(
            !component.cpu_history.contains_key(&1),
            "the history graph should only gain a sample once per second (issue #66), not every tick"
        );
    }

    #[test]
    fn cpu_window_anchor_resets_once_the_window_elapses() {
        let (tx, rx) = std_mpsc::channel();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            cpu_window_anchor: HashMap::from([(1, (0, Duration::from_millis(900)))]),
            ..Default::default()
        };

        tx.send(vec![BrtProcess {
            pid: 1,
            cpu_ticks: 42,
            ..Default::default()
        }])
        .unwrap();
        component.update(Action::Update(200)).unwrap();

        assert_eq!(
            component.cpu_window_anchor[&1],
            (42, Duration::ZERO),
            "crossing CPU_WINDOW should re-anchor on the current ticks and restart the elapsed clock"
        );
        assert_eq!(
            component.cpu_history[&1].len(),
            1,
            "crossing CPU_WINDOW should record exactly one history sample (issue #66)"
        );
    }

    #[test]
    fn action_update_prunes_cpu_window_anchor_for_processes_that_have_exited() {
        let (tx, rx) = std_mpsc::channel();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            cpu_window_anchor: HashMap::from([(1, (0, Duration::ZERO)), (2, (0, Duration::ZERO))]),
            ..Default::default()
        };

        tx.send(vec![BrtProcess {
            pid: 1,
            cpu_ticks: 5,
            ..Default::default()
        }])
        .unwrap();
        component.update(Action::Update(200)).unwrap();

        assert!(
            component.cpu_window_anchor.contains_key(&1),
            "a still-running pid's anchor should survive"
        );
        assert!(
            !component.cpu_window_anchor.contains_key(&2),
            "an exited pid's anchor should be pruned"
        );
    }

    #[test]
    fn init_seeds_the_scan_thread_interval_from_the_configured_update_ms() {
        let mut component = ProcessesComponent {
            initial_scan_interval_ms: 2500,
            ..Default::default()
        };

        component.init(Size::new(0, 0)).unwrap();

        assert_eq!(
            component
                .scan_interval_ms
                .as_ref()
                .unwrap()
                .load(Ordering::Relaxed),
            2500
        );
    }

    #[test]
    fn init_logs_one_sentence_style_startup_line_instead_of_bare_markers() {
        let mut component = ProcessesComponent::default();
        let log = crate::logging::LogBuffer::new(50);
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            component.init(Size::new(0, 0)).unwrap();
        });

        let lines = log.lines();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("Started the process-scan background thread")),
            "expected a single startup line, got {lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.contains("init start") || line.contains("init end")),
            "bare debug markers should be gone, got {lines:?}"
        );
    }

    #[test]
    fn update_interval_changed_retargets_the_scan_thread_interval() {
        let scan_interval_ms = Arc::new(AtomicU64::new(200));
        let mut component = ProcessesComponent {
            scan_interval_ms: Some(scan_interval_ms.clone()),
            ..Default::default()
        };

        component
            .update(Action::UpdateIntervalChanged(1000))
            .unwrap();

        assert_eq!(scan_interval_ms.load(Ordering::Relaxed), 1000);
    }

    #[test]
    fn entering_filter_mode_starts_editing() {
        let mut component = ProcessesComponent::default();

        component.update(Action::EnterFilterMode).unwrap();

        assert!(component.filtering);
    }

    #[test]
    fn filter_input_appends_to_the_filter_text_while_editing() {
        let mut component = ProcessesComponent::default();
        component.update(Action::EnterFilterMode).unwrap();

        component.update(Action::FilterInput('a')).unwrap();
        component.update(Action::FilterInput('b')).unwrap();

        assert_eq!(component.filter_text, "ab");
    }

    #[test]
    fn filter_input_is_ignored_while_not_editing() {
        let mut component = ProcessesComponent::default();

        component.update(Action::FilterInput('a')).unwrap();

        assert_eq!(component.filter_text, "");
    }

    #[test]
    fn filter_backspace_removes_the_last_character_while_editing() {
        let mut component = ProcessesComponent::default();
        component.update(Action::EnterFilterMode).unwrap();
        component.update(Action::FilterInput('a')).unwrap();
        component.update(Action::FilterInput('b')).unwrap();

        component.update(Action::FilterBackspace).unwrap();

        assert_eq!(component.filter_text, "a");
    }

    #[test]
    fn confirming_the_filter_stops_editing_and_keeps_the_text() {
        let mut component = ProcessesComponent::default();
        component.update(Action::EnterFilterMode).unwrap();
        component.update(Action::FilterInput('a')).unwrap();

        component.update(Action::ConfirmFilter).unwrap();

        assert!(!component.filtering);
        assert_eq!(component.filter_text, "a");
    }

    #[test]
    fn cancelling_the_filter_stops_editing_and_clears_the_text() {
        let mut component = ProcessesComponent::default();
        component.update(Action::EnterFilterMode).unwrap();
        component.update(Action::FilterInput('a')).unwrap();

        component.update(Action::CancelFilter).unwrap();

        assert!(!component.filtering);
        assert_eq!(component.filter_text, "");
    }

    #[test]
    fn action_update_only_keeps_processes_matching_the_filter() {
        let (tx, rx) = std_mpsc::channel();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            filter_text: "fire".to_string(),
            ..Default::default()
        };

        tx.send(vec![
            process(1, "firefox", "x", 1, "x", 1, 1.0),
            process(2, "bash", "x", 1, "x", 1, 1.0),
        ])
        .unwrap();
        component.update(Action::Update(1000)).unwrap();

        let pids: Vec<i32> = component.processes.iter().map(|p| p.pid).collect();
        assert_eq!(pids, vec![1]);
    }

    #[test]
    fn action_update_clamps_the_selection_when_the_process_list_shrinks() {
        let (tx, rx) = std_mpsc::channel();
        let mut state = TableState::default();
        state.select(Some(5));
        let mut component = ProcessesComponent {
            rx: Some(rx),
            state,
            ..Default::default()
        };

        tx.send(vec![
            process(1, "a", "x", 1, "x", 1, 1.0),
            process(2, "b", "x", 1, "x", 1, 1.0),
        ])
        .unwrap();
        component.update(Action::Update(1000)).unwrap();

        assert_eq!(component.state.selected(), Some(1));
    }

    #[test]
    fn action_update_clears_the_selection_when_the_process_list_becomes_empty() {
        let (tx, rx) = std_mpsc::channel();
        let mut state = TableState::default();
        state.select(Some(0));
        let mut component = ProcessesComponent {
            rx: Some(rx),
            state,
            ..Default::default()
        };

        tx.send(vec![]).unwrap();
        component.update(Action::Update(1000)).unwrap();

        assert_eq!(component.state.selected(), None);
    }

    #[test]
    fn action_update_prunes_cpu_history_for_processes_that_have_exited() {
        let (tx, rx) = std_mpsc::channel();
        let mut component = ProcessesComponent {
            rx: Some(rx),
            processes: vec![BrtProcess {
                pid: 1,
                cpu_ticks: 100,
                ..Default::default()
            }],
            ..Default::default()
        };
        component.cpu_history.insert(1, VecDeque::from([10.0]));
        component.cpu_history.insert(2, VecDeque::from([20.0]));

        tx.send(vec![BrtProcess {
            pid: 1,
            cpu_ticks: 200,
            ..Default::default()
        }])
        .unwrap();
        component.update(Action::Update(1000)).unwrap();

        assert!(
            component.cpu_history.contains_key(&1),
            "a still-running pid's history should survive"
        );
        assert!(
            !component.cpu_history.contains_key(&2),
            "an exited pid's history should be pruned"
        );
    }
}
