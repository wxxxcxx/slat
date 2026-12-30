//! Pure per-window Maximize state transitions, focus-driven auto-exit
//! (ADR-0023 Amendment), and view-hide exit invariant for [`CoreMachine`].

use super::layout::compute_placement;
use super::{CommandOutcome, CommandRejection, CoreMachine, Effect};
use crate::{LogicalWindowId, Rect, SpaceId};

impl CoreMachine {
    pub(super) fn cmd_maximize(
        &mut self,
        focused: Option<LogicalWindowId>,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };

        // Pressing Maximize while already maximizing exits and restores layout.
        if let Some(target) = self.maximized_window(space) {
            let mut effects = self.exit_maximize_in_space(space);
            effects.push(Effect::Focus { id: target });
            return (CommandOutcome::Applied { changed: true }, effects);
        }

        let Some(target) = focused else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };
        let in_space = self
            .spaces
            .get(&space)
            .is_some_and(|state| state.chain.contains(target) || state.floating.contains(target));
        if !in_space {
            return (
                CommandOutcome::Rejected(CommandRejection::Unsupported),
                Vec::new(),
            );
        }
        let Some(facts) = self.windows.get(&target) else {
            return (
                CommandOutcome::Rejected(CommandRejection::Unsupported),
                Vec::new(),
            );
        };
        if !facts.is_maximizable() {
            return (
                CommandOutcome::Rejected(CommandRejection::Unsupported),
                Vec::new(),
            );
        }
        let Some(visible_frame) = self.visible_frame_for_space(space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };

        let max_rect = self.maximize_target_rect(visible_frame);
        let constraints = facts.constraints;
        let hide_ids: Vec<LogicalWindowId> = self
            .spaces
            .get(&space)
            .map(|state| {
                state
                    .chain
                    .window_ids()
                    .into_iter()
                    .chain(state.floating.order().iter().copied())
                    .filter(|&id| {
                        id != target
                            && self
                                .windows
                                .get(&id)
                                .is_some_and(|win| win.is_standard && win.is_manageable())
                    })
                    .collect()
            })
            .unwrap_or_default();

        if let Some(state) = self.spaces.get_mut(&space) {
            state.maximized = Some(target);
        }
        self.touch_mru(space, target);

        let mut effects = Vec::with_capacity(hide_ids.len() + 3);
        for id in hide_ids {
            effects.push(Effect::Hide { id });
        }
        effects.push(Effect::Place {
            id: target,
            frame: compute_placement(max_rect, constraints),
            slot: max_rect,
        });
        effects.push(Effect::Focus { id: target });
        effects.push(Effect::Raise { id: target });
        (CommandOutcome::Applied { changed: true }, effects)
    }

    /// Exit Maximize in `space` and return restoring full-target layout effects.
    pub(super) fn exit_maximize_in_space(&mut self, space: SpaceId) -> Vec<Effect> {
        let Some(state) = self.spaces.get_mut(&space) else {
            return Vec::new();
        };
        if state.maximized.take().is_none() {
            return Vec::new();
        }
        let floating_order: Vec<LogicalWindowId> = state.floating.raise_sequence().to_vec();
        let mut effects = self.layout_effects_for_space(space);
        for id in floating_order {
            effects.push(Effect::Raise { id });
        }
        effects
    }

    /// ADR-0023 Amendment: focusing another managed standard window of a
    /// maximizing Space automatically exits Maximize and restores layout;
    /// focusing the target, a non-standard sheet/dialog, an unmanaged window,
    /// or another Space keeps Maximize frozen.
    pub(super) fn evaluate_maximize_on_focus(&mut self, focused: LogicalWindowId) -> Vec<Effect> {
        let Some(facts) = self.windows.get(&focused) else {
            return Vec::new();
        };
        let space = facts.space;
        let Some(target) = self.maximized_window(space) else {
            return Vec::new();
        };
        if focused == target {
            return Vec::new();
        }
        if !facts.is_standard {
            return Vec::new();
        }
        let managed_in_space = self
            .spaces
            .get(&space)
            .is_some_and(|state| state.chain.contains(focused) || state.floating.contains(focused));
        if !managed_in_space {
            return Vec::new();
        }
        self.exit_maximize_in_space(space)
    }

    /// View-hide invariant (ADR-0048 §1, Ticket 07): any maximizing Space that
    /// is no longer in `visible_spaces` automatically exits Maximize so hiding
    /// the target window never leaves the Space locked.
    pub(super) fn exit_maximize_on_hidden_spaces(
        &mut self,
        visible_spaces: &[SpaceId],
    ) -> Vec<Effect> {
        let to_exit: Vec<SpaceId> = self
            .spaces
            .iter()
            .filter_map(|(&space, state)| {
                (state.maximized.is_some() && !visible_spaces.contains(&space)).then_some(space)
            })
            .collect();
        let mut effects = Vec::new();
        for space in to_exit {
            effects.extend(self.exit_maximize_in_space(space));
        }
        effects
    }

    pub(super) fn maximize_target_rect(&self, visible_frame: Rect) -> Rect {
        let padded = self.layout_params.space_padding.inset(visible_frame);
        let pad = self.layout_params.container_padding.max(0.0);
        Rect::new(
            padded.origin.x + pad,
            padded.origin.y + pad,
            (padded.size.width - pad * 2.0).max(0.0),
            (padded.size.height - pad * 2.0).max(0.0),
        )
    }
}
