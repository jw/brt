use super::Component;
use crate::action::Action;
use crate::components::fps::FpsCounter;
use color_eyre::Result;
use ratatui::prelude::*;

#[derive(Default)]
pub struct Footer<'a> {
    fps: FpsCounter<'a>,
}

impl Component for Footer<'_> {
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Tick => {
                let _ = self.fps.update(Action::Tick);
            }
            Action::Render => {
                let _ = self.fps.update(Action::Render);
            }
            _ => {}
        }
        Ok(None)
    }
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let paragraph = self.fps.widget.clone().right_aligned();
        frame.render_widget(paragraph, area);

        Ok(())
    }
}
