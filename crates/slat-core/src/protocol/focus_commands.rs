//! Pure focus navigation, MRU fallback ordering, cross-display focus, and
//! config-driven pointer warping for [`CoreMachine`].

use super::layout::{compute_slot_rects, directional_chain_neighbour_with_wrapping};
use super::{CommandOutcome, CommandRejection, CoreMachine, Effect, FocusSnapshot};
use crate::{
    DisplayInfo, DisplayTarget, FocusCommand, FocusOwner, LogicalWindowId, Point, Rect, SpaceId,
    current_space_is_fullscreen, focus_display, resolve_display_target,
};

impl CoreMachine {
    pub(super) fn cmd_focus(
        &mut self,
        command: FocusCommand,
        snapshot: &FocusSnapshot,
    ) -> (CommandOutcome, Vec<Effect>) {
        let Some(space) = self.active_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        let owner = self.focus_owner_in_space(space, snapshot.window);
        let Some(state) = self.spaces.get(&space) else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoFocusedWindow),
                Vec::new(),
            );
        };

        let target = match owner {
            FocusOwner::None => match command {
                FocusCommand::Floating => state.floating.entry_point(),
                FocusCommand::Tiling => self.mru_tiled_in_space(space),
                FocusCommand::Last => state
                    .chain
                    .window_ids()
                    .last()
                    .copied()
                    .or_else(|| state.floating.entry_point()),
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down
                | FocusCommand::Next
                | FocusCommand::Prev
                | FocusCommand::First
                | FocusCommand::ToggleLayer => self.mru_entry_in_space(space),
            },
            FocusOwner::Floating(_) => match command {
                FocusCommand::Floating => state.floating.entry_point(),
                FocusCommand::Tiling | FocusCommand::ToggleLayer => self.mru_tiled_in_space(space),
                FocusCommand::First => state.chain.window_ids().first().copied(),
                FocusCommand::Last => state.chain.window_ids().last().copied(),
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down
                | FocusCommand::Next
                | FocusCommand::Prev => None,
            },
            FocusOwner::Tiling(current) => match command {
                FocusCommand::Left
                | FocusCommand::Right
                | FocusCommand::Up
                | FocusCommand::Down => command.direction().and_then(|dir| {
                    directional_chain_neighbour_with_wrapping(
                        &state.chain,
                        current,
                        dir,
                        self.layout_params.focus_wrapping,
                    )
                }),
                FocusCommand::Next => state
                    .chain
                    .position(current)
                    .and_then(|index| state.chain.window_ids().get(index + 1).copied()),
                FocusCommand::Prev => state.chain.position(current).and_then(|index| {
                    index
                        .checked_sub(1)
                        .and_then(|prev| state.chain.window_ids().get(prev).copied())
                }),
                FocusCommand::First | FocusCommand::Tiling => {
                    state.chain.window_ids().first().copied()
                }
                FocusCommand::Last => state.chain.window_ids().last().copied(),
                FocusCommand::Floating | FocusCommand::ToggleLayer => state.floating.entry_point(),
            },
        };

        let Some(target_id) = target else {
            let reason =
                if owner == FocusOwner::None && state.chain.is_empty() && state.floating.is_empty()
                {
                    CommandRejection::NoFocusedWindow
                } else {
                    CommandRejection::NoNeighbour
                };
            return (CommandOutcome::Rejected(reason), Vec::new());
        };

        if Some(target_id)
            == owner
                .tiling_window_id()
                .or_else(|| owner.floating_window_id())
        {
            return (CommandOutcome::Applied { changed: false }, Vec::new());
        }

        if let Some(state) = self.spaces.get_mut(&space)
            && state.floating.contains(target_id)
        {
            state.floating.touch_recency(target_id);
        }
        self.touch_mru(space, target_id);
        let effects = self.focus_effects_for_window(space, target_id);
        (CommandOutcome::Applied { changed: true }, effects)
    }

    pub(super) fn cmd_focus_display(
        &mut self,
        target: &DisplayTarget,
        snapshot: &FocusSnapshot,
    ) -> (CommandOutcome, Vec<Effect>) {
        if self.displays.is_empty() {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        }
        let infos: Vec<DisplayInfo> = self
            .displays
            .iter()
            .map(super::DisplayTopology::to_display_info)
            .collect();
        let focused_spaces = snapshot
            .window
            .and_then(|id| self.windows.get(&id))
            .map(|facts| [facts.space]);
        let remembered = snapshot
            .active_display
            .as_ref()
            .or(self.active_display.as_ref());
        let Some(current_display) =
            focus_display(&infos, focused_spaces.as_ref().map(|s| &s[..]), remembered)
        else {
            return (
                CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                Vec::new(),
            );
        };

        let target_display = match target {
            DisplayTarget::Direction(_) => {
                let Some(display) = resolve_display_target(&infos, &current_display.id, target)
                else {
                    return (
                        CommandOutcome::Rejected(CommandRejection::NoNeighbour),
                        Vec::new(),
                    );
                };
                display
            }
            DisplayTarget::Id(_) => {
                let Some(display) = resolve_display_target(&infos, &current_display.id, target)
                else {
                    return (
                        CommandOutcome::Rejected(CommandRejection::InvalidTarget),
                        Vec::new(),
                    );
                };
                display
            }
        };

        if target_display.id == current_display.id {
            return (CommandOutcome::Applied { changed: false }, Vec::new());
        }

        // Native fullscreen Space: pointer-only answer; leave active_space untouched (spec §6.4).
        if current_space_is_fullscreen(&target_display) {
            self.active_display = Some(target_display.id);
            return (
                CommandOutcome::Applied { changed: true },
                vec![Effect::WarpPointer {
                    point: rect_center(target_display.visible_frame),
                }],
            );
        }

        let Some(target_space) = target_display.current_space else {
            return (
                CommandOutcome::Rejected(CommandRejection::NoActiveSpace),
                Vec::new(),
            );
        };
        self.active_display = Some(target_display.id);
        self.active_space = Some(target_space);

        if let Some(target_window) = self.mru_entry_in_space(target_space) {
            self.touch_mru(target_space, target_window);
            let effects = self.focus_effects_for_window(target_space, target_window);
            (CommandOutcome::Applied { changed: true }, effects)
        } else {
            (
                CommandOutcome::Applied { changed: true },
                vec![Effect::WarpPointer {
                    point: rect_center(target_display.visible_frame),
                }],
            )
        }
    }

    pub(super) fn focus_owner_in_space(
        &self,
        space: SpaceId,
        window: Option<LogicalWindowId>,
    ) -> FocusOwner {
        let Some(window_id) = window else {
            return FocusOwner::None;
        };
        let Some(state) = self.spaces.get(&space) else {
            return FocusOwner::None;
        };
        if state.chain.contains(window_id) {
            FocusOwner::Tiling(window_id)
        } else if state.floating.contains(window_id) {
            FocusOwner::Floating(window_id)
        } else {
            FocusOwner::None
        }
    }

    pub(super) fn mru_tiled_in_space(&self, space: SpaceId) -> Option<LogicalWindowId> {
        let state = self.spaces.get(&space)?;
        state
            .mru
            .iter()
            .copied()
            .find(|id| state.chain.contains(*id))
            .or_else(|| state.chain.window_ids().first().copied())
    }

    pub(super) fn mru_entry_in_space(&self, space: SpaceId) -> Option<LogicalWindowId> {
        let state = self.spaces.get(&space)?;
        state
            .mru
            .iter()
            .copied()
            .find(|id| state.chain.contains(*id) || state.floating.contains(*id))
            .or_else(|| state.chain.window_ids().first().copied())
            .or_else(|| state.floating.entry_point())
    }

    pub(super) fn touch_mru(&mut self, space: SpaceId, id: LogicalWindowId) {
        let state = self.spaces.entry(space).or_default();
        state.mru.retain(|existing| *existing != id);
        state.mru.insert(0, id);
    }

    pub(super) fn focus_effects_for_window(
        &self,
        space: SpaceId,
        id: LogicalWindowId,
    ) -> Vec<Effect> {
        let mut effects = vec![Effect::Focus { id }, Effect::Raise { id }];
        if self.layout_params.warp_pointer_on_focus
            && let Some(point) = self.warp_target_for_window(space, id)
        {
            effects.push(Effect::WarpPointer { point });
        }
        effects
    }

    fn warp_target_for_window(&self, space: SpaceId, id: LogicalWindowId) -> Option<Point> {
        let visible_frame = self.visible_frame_for_space(space)?;
        let state = self.spaces.get(&space)?;
        if state.chain.contains(id) {
            let rects = compute_slot_rects(
                &state.chain,
                &state.profile,
                visible_frame,
                &self.layout_params,
            );
            if let Some((_, rect)) = rects.into_iter().find(|(win_id, _)| *win_id == id) {
                return Some(rect_center(rect));
            }
        }
        Some(rect_center(visible_frame))
    }
}

fn rect_center(rect: Rect) -> Point {
    Point::new(
        rect.origin.x + rect.size.width / 2.0,
        rect.origin.y + rect.size.height / 2.0,
    )
}
