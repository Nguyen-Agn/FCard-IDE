//! Back / Forward over `fcard_logic::nav::History` (design 5.1 Navigation).

use gpui_kit::{Context, Window};

use crate::{contracts::Location, workspace::Workspace};

impl Workspace {
    pub fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(loc) = self.history.back() {
            self.jump(&loc, window, cx);
        }
    }

    pub fn forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(loc) = self.history.forward() {
            self.jump(&loc, window, cx);
        }
    }

    fn jump(&mut self, loc: &Location, window: &mut Window, cx: &mut Context<Self>) {
        self.open_location(loc, false, window, cx);
    }
}
