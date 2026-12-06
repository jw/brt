use color_eyre::Result;
use crossterm::event::KeyEvent;
use ratatui::prelude::{Constraint, Layout, Rect};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tracing::{debug, info};

use crate::components::cpu::CpuComponent;
use crate::components::debug::DebugPanel;
use crate::components::disk::DiskComponent;
use crate::components::footer::Footer;
use crate::components::header::Header;
use crate::components::mem::MemComponent;
use crate::components::processes::ProcessesComponent;
use crate::{
    action::Action,
    components::{Component, RowSize},
    config::Config,
    tui::{Event, Tui},
};

// The step `+`/`-` adjusts the update interval by, and its floor: below
// this, an ever-higher update rate stops being a meaningful knob and
// risks a near-zero `Duration` (see cli.rs's `positive_finite`, which
// guards the same thing for the initial --update-rate flag).
const UPDATE_INTERVAL_STEP_MS: i64 = 100;
const MIN_UPDATE_INTERVAL_MS: u64 = 100;

fn adjust_update_interval_ms(current_ms: u64, delta_ms: i64) -> u64 {
    current_ms
        .saturating_add_signed(delta_ms)
        .max(MIN_UPDATE_INTERVAL_MS)
}

pub struct App {
    config: Config,
    tick_rate: f64,
    frame_rate: f64,
    update_rate: f64,
    update_interval_ms: u64,
    header: Header<'static>,
    cpu: CpuComponent,
    mem: MemComponent,
    disk: DiskComponent,
    processes: ProcessesComponent,
    debug: DebugPanel,
    footer: Footer<'static>,
    should_quit: bool,
    should_suspend: bool,
    mode: Mode,
    last_tick_key_events: Vec<KeyEvent>,
    action_tx: mpsc::UnboundedSender<Action>,
    action_rx: mpsc::UnboundedReceiver<Action>,
}

#[derive(Default, Debug, Copy, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Home,
}

impl App {
    pub fn new(tick_rate: f64, frame_rate: f64, update_rate: f64, config: Config) -> Result<Self> {
        let (action_tx, action_rx) = mpsc::unbounded_channel();
        Ok(Self {
            tick_rate,
            frame_rate,
            update_rate,
            update_interval_ms: (1000.0 / update_rate).round() as u64,
            header: Header::default(),
            cpu: CpuComponent::default(),
            mem: MemComponent::default(),
            disk: DiskComponent::default(),
            processes: ProcessesComponent::default(),
            debug: DebugPanel::default(),
            footer: Footer::default(),
            should_quit: false,
            should_suspend: false,
            config,
            mode: Mode::Home,
            last_tick_key_events: Vec::new(),
            action_tx,
            action_rx,
        })
    }

    pub async fn run(&mut self) -> Result<()> {
        let mut tui = Tui::new()?
            // .mouse(true) // uncomment this line to enable mouse support
            .tick_rate(self.tick_rate)
            .frame_rate(self.frame_rate)
            .update_rate(self.update_rate);
        tui.enter()?;
        self.action_tx
            .send(Action::UpdateIntervalChanged(self.update_interval_ms))?;

        let action_tx = self.action_tx.clone();
        for component in self.components_mut() {
            component.register_action_handler(action_tx.clone())?;
        }
        let config = self.config.clone();
        for component in self.components_mut() {
            component.register_config_handler(config.clone())?;
        }
        for component in self.components_mut() {
            component.init(tui.size()?)?;
        }

        let action_tx = self.action_tx.clone();
        loop {
            self.handle_events(&mut tui).await?;
            self.handle_actions(&mut tui)?;
            if self.should_suspend {
                tui.suspend().await?;
                action_tx.send(Action::Resume)?;
                action_tx.send(Action::ClearScreen)?;
                // tui.mouse(true);
                tui.resume()?;
            } else if self.should_quit {
                tui.stop().await?;
                break;
            }
        }
        tui.exit().await?;
        Ok(())
    }

    async fn handle_events(&mut self, tui: &mut Tui) -> Result<()> {
        let Some(event) = tui.next_event().await else {
            return Ok(());
        };
        let action_tx = self.action_tx.clone();
        match event {
            Event::Quit => action_tx.send(Action::Quit)?,
            Event::Tick => action_tx.send(Action::Tick)?,
            Event::Render => action_tx.send(Action::Render)?,
            Event::Update(since) => action_tx.send(Action::Update(since.as_millis()))?,
            Event::Resize(x, y) => action_tx.send(Action::Resize(x, y))?,
            Event::Key(key) => self.handle_key_event(key)?,
            _ => {}
        }
        for component in self.components_mut() {
            if let Some(action) = component.handle_events(Some(event.clone()))? {
                action_tx.send(action)?;
            }
        }
        Ok(())
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<()> {
        info!("key event: {:?}", key);
        let action_tx = self.action_tx.clone();
        let Some(keymap) = self.config.keybindings.get(&self.mode) else {
            info!("No keybindings found");
            return Ok(());
        };
        match keymap.get(&vec![key]) {
            Some(action) => {
                info!("Got action: {action:?}");
                action_tx.send(action.clone())?;
            }
            _ => {
                // If the key was not handled as a single key action,
                // then consider it for multi-key combinations.
                self.last_tick_key_events.push(key);

                // Check for multi-key combinations
                if let Some(action) = keymap.get(&self.last_tick_key_events) {
                    info!("Got multikey action: {action:?}");
                    action_tx.send(action.clone())?;
                }
            }
        }
        Ok(())
    }

    fn handle_actions(&mut self, tui: &mut Tui) -> Result<()> {
        while let Ok(action) = self.action_rx.try_recv() {
            if action != Action::Tick && action != Action::Render {
                debug!("Action: {action:?}");
            }
            match action {
                Action::Tick => {
                    self.last_tick_key_events.drain(..);
                }
                Action::Quit => self.should_quit = true,
                Action::Suspend => self.should_suspend = true,
                Action::Resume => self.should_suspend = false,
                Action::ClearScreen => tui.terminal.clear()?,
                Action::Resize(w, h) => self.handle_resize(tui, w, h)?,
                Action::Render => self.render(tui)?,
                Action::IncreaseUpdateInterval | Action::DecreaseUpdateInterval => {
                    let delta = if action == Action::IncreaseUpdateInterval {
                        UPDATE_INTERVAL_STEP_MS
                    } else {
                        -UPDATE_INTERVAL_STEP_MS
                    };
                    self.update_interval_ms =
                        adjust_update_interval_ms(self.update_interval_ms, delta);
                    tui.set_update_rate(1000.0 / self.update_interval_ms as f64);
                    self.action_tx
                        .send(Action::UpdateIntervalChanged(self.update_interval_ms))?;
                }
                _ => {}
            }
            let action_tx = self.action_tx.clone();
            for component in self.components_mut() {
                if let Some(action) = component.update(action.clone())? {
                    action_tx.send(action)?
                };
            }
        }
        Ok(())
    }

    fn components_mut(&mut self) -> [&mut dyn Component; 7] {
        [
            &mut self.header,
            &mut self.cpu,
            &mut self.mem,
            &mut self.disk,
            &mut self.processes,
            &mut self.debug,
            &mut self.footer,
        ]
    }

    fn handle_resize(&mut self, tui: &mut Tui, w: u16, h: u16) -> Result<()> {
        tui.resize(Rect::new(0, 0, w, h))?;
        self.render(tui)?;
        Ok(())
    }

    fn render(&mut self, tui: &mut Tui) -> Result<()> {
        let action_tx = self.action_tx.clone();
        tui.draw(|frame| {
            let [header_area, cpu_area, mem_area, disk_area, processes_area, debug_area, footer_area] =
                layout_rows(
                    frame.area(),
                    [
                        self.header.row_size(),
                        self.cpu.row_size(),
                        self.mem.row_size(),
                        self.disk.row_size(),
                        self.processes.row_size(),
                        self.debug.row_size(),
                        self.footer.row_size(),
                    ],
                );
            for (component, area) in [
                (&mut self.header as &mut dyn Component, header_area),
                (&mut self.cpu as &mut dyn Component, cpu_area),
                (&mut self.mem as &mut dyn Component, mem_area),
                (&mut self.disk as &mut dyn Component, disk_area),
                (&mut self.processes as &mut dyn Component, processes_area),
                (&mut self.debug as &mut dyn Component, debug_area),
                (&mut self.footer as &mut dyn Component, footer_area),
            ] {
                if let Err(err) = component.draw(frame, area) {
                    let _ = action_tx.send(Action::Error(format!("Failed to draw: {err:?}")));
                }
            }
        })?;
        Ok(())
    }
}

/// Resolves each row's `RowSize` into a `Rect`, splitting `area` top to
/// bottom. Fixed rows (`percent == 0`) get exactly `min`; flexible rows
/// share the rest by weight (`percent`), then get clamped to their own
/// `min`/`max` and the layout is re-run once so the still-flexible rows
/// absorb the difference. One clamp-and-reflow pass, not a full iterative
/// solver — enough for a handful of rows each hitting at most one bound.
fn layout_rows<const N: usize>(area: Rect, sizes: [RowSize; N]) -> [Rect; N] {
    let constraints = |overrides: &[Option<u16>; N]| -> Vec<Constraint> {
        sizes
            .iter()
            .zip(overrides)
            .map(|(size, &clamped)| match clamped {
                Some(height) => Constraint::Length(height),
                None if size.percent == 0 => Constraint::Length(size.min),
                None => Constraint::Fill(size.percent),
            })
            .collect()
    };

    let no_overrides = [None; N];
    let areas: [Rect; N] = Layout::vertical(constraints(&no_overrides)).areas(area);

    let mut overrides = no_overrides;
    let mut needs_reflow = false;
    for (i, size) in sizes.iter().enumerate() {
        if size.percent == 0 {
            continue;
        }
        let height = areas[i].height;
        let clamped = height.max(size.min).min(size.max.unwrap_or(u16::MAX));
        if clamped != height {
            overrides[i] = Some(clamped);
            needs_reflow = true;
        }
    }

    if needs_reflow {
        Layout::vertical(constraints(&overrides)).areas(area)
    } else {
        areas
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjust_update_interval_ms_steps_up_and_down() {
        assert_eq!(adjust_update_interval_ms(500, UPDATE_INTERVAL_STEP_MS), 600);
        assert_eq!(
            adjust_update_interval_ms(500, -UPDATE_INTERVAL_STEP_MS),
            400
        );
    }

    #[test]
    fn adjust_update_interval_ms_does_not_go_below_the_floor() {
        assert_eq!(
            adjust_update_interval_ms(MIN_UPDATE_INTERVAL_MS, -UPDATE_INTERVAL_STEP_MS),
            MIN_UPDATE_INTERVAL_MS
        );
    }

    #[test]
    fn hidden_debug_row_collapses_to_zero_height() {
        let area = Rect::new(0, 0, 80, 24);
        let sizes = [
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            }, // header
            RowSize {
                min: 3,
                max: None,
                percent: 100,
            }, // processes
            RowSize {
                min: 0,
                max: Some(0),
                percent: 0,
            }, // debug, hidden
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            }, // footer
        ];

        let areas = layout_rows(area, sizes);

        assert_eq!(areas[2].height, 0);
    }

    #[test]
    fn shown_debug_row_gets_its_fixed_height() {
        let area = Rect::new(0, 0, 80, 24);
        let sizes = [
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            },
            RowSize {
                min: 3,
                max: None,
                percent: 100,
            },
            RowSize {
                min: 8,
                max: Some(8),
                percent: 0,
            }, // debug, shown
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            },
        ];

        let areas = layout_rows(area, sizes);

        assert_eq!(areas[2].height, 8);
    }

    #[test]
    fn a_flexible_row_capped_by_max_gives_its_leftover_to_the_other_flexible_row() {
        let area = Rect::new(0, 0, 80, 20);
        let sizes = [
            RowSize {
                min: 0,
                max: Some(5),
                percent: 50,
            },
            RowSize {
                min: 0,
                max: None,
                percent: 50,
            },
        ];

        let areas = layout_rows(area, sizes);

        assert_eq!(areas[0].height, 5, "capped at its max");
        assert_eq!(
            areas[1].height, 15,
            "the uncapped row should absorb what the capped one gave up"
        );
    }
}
