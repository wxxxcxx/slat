//! Shared snapshot helper for `CoreMachine::apply_facts` protocol tests.

use super::{CoreMachine, DisplaySpaces, Effect, WindowFacts, WindowOrigin, WorldFacts};
use crate::{LogicalWindowId, SpaceId};

#[derive(Debug, Clone, Default)]
pub(super) struct TestWorld {
    pub(super) facts: WorldFacts,
}

impl TestWorld {
    pub(super) fn with_displays(displays: Vec<DisplaySpaces>) -> Self {
        Self {
            facts: WorldFacts {
                windows: Vec::new(),
                focus: None,
                displays,
            },
        }
    }

    pub(super) fn apply(&mut self, core: &mut CoreMachine) -> Vec<Effect> {
        let effects = core.apply_facts(&self.facts);
        for win in &mut self.facts.windows {
            win.origin = WindowOrigin::Existing;
        }
        effects
    }

    pub(super) fn add_window(&mut self, core: &mut CoreMachine, win: WindowFacts) -> Vec<Effect> {
        self.facts.windows.push(win);
        self.apply(core)
    }

    pub(super) fn update_window(
        &mut self,
        core: &mut CoreMachine,
        win: WindowFacts,
    ) -> Vec<Effect> {
        if let Some(existing) = self.facts.windows.iter_mut().find(|w| w.id == win.id) {
            *existing = win;
        } else {
            self.facts.windows.push(win);
        }
        self.apply(core)
    }

    pub(super) fn remove_window(
        &mut self,
        core: &mut CoreMachine,
        id: LogicalWindowId,
    ) -> Vec<Effect> {
        self.facts.windows.retain(|w| w.id != id);
        if self.facts.focus == Some(id) {
            self.facts.focus = None;
        }
        self.apply(core)
    }

    pub(super) fn set_focus(
        &mut self,
        core: &mut CoreMachine,
        focus: Option<LogicalWindowId>,
    ) -> Vec<Effect> {
        self.facts.focus = focus;
        self.apply(core)
    }

    pub(super) fn switch_display_space(
        &mut self,
        core: &mut CoreMachine,
        display_index: usize,
        space: SpaceId,
    ) -> Vec<Effect> {
        self.facts.displays[display_index].current_space = Some(space);
        self.apply(core)
    }
}
