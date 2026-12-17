use super::*;

/// Result of dispatching a Space move and waiting for live membership.
///
/// One implementation serves the container command, the rule follow path and
/// `rules undo`; the caller decides how a partial/timeout result is reported.
#[derive(Debug, Clone, Copy)]
pub(in crate::engine_host) struct SpaceMoveReadback {
    pub(in crate::engine_host) dispatch: WindowSpaceMoveOutcome,
    /// How many windows the live read placed in the target and no longer in the
    /// source Space.
    pub(in crate::engine_host) observed: usize,
    /// Every window confirmed: target present, source absent.
    pub(in crate::engine_host) confirmed: bool,
}

/// Everything a confirmed rule move needs for its engine commit.
pub(in crate::engine_host) struct RuleMoveCommit<'a> {
    pub(in crate::engine_host) source_space: SpaceId,
    pub(in crate::engine_host) target_space: SpaceId,
    pub(in crate::engine_host) container: ContainerId,
    pub(in crate::engine_host) source_display: &'a DisplayInfo,
    pub(in crate::engine_host) target_display: &'a DisplayInfo,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn move_focused_container_to_space(
        &mut self,
        target: SpaceTarget,
        follow: bool,
    ) -> ContainerMoveOutcome {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return ContainerMoveOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return ContainerMoveOutcome::Failed;
        };
        let Some(resolved) = resolve_space_target(&displays, &focus_display.id, &target) else {
            if let SpaceTarget::Index(index) = &target {
                self.report_space_index_out_of_range(&focus_display, *index);
            }
            return ContainerMoveOutcome::Failed;
        };
        let Some(focus) = self.resolve_command_focus(&EngineCommand::Swap(FocusDirection::Right))
        else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        let Some(container_id) = self.focused_container_id_for(focus) else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        let Some(moving_window_id) = focus
            .tiling_window_id()
            .or_else(|| focus.floating_window_id())
        else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        // Tiling ContainerIDs are Spine ids keyed by slot and therefore repeat
        // across Known Spaces (`t:1` is slot 0 everywhere). The source Space
        // must come from the moving window, whose id is globally unique —
        // exactly how display moves resolve it. Looking it up by container id
        // answers the lowest known Space, which for a high-to-low move is the
        // target itself and reads as `Noop` (RM-SPACE-002).
        let Some(source_space) = self.spaces.window_space(moving_window_id) else {
            return ContainerMoveOutcome::Failed;
        };
        self.move_focused_container_to_resolved_space(
            container_id,
            moving_window_id,
            source_space,
            resolved,
            focus_display,
            follow,
        )
    }

    pub(crate) fn move_focused_container_to_display(
        &mut self,
        target: DisplayTarget,
        follow: bool,
    ) -> ContainerMoveOutcome {
        let Some(focus) = self.resolve_command_focus(&EngineCommand::Swap(FocusDirection::Right))
        else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        if focus.is_floating() {
            return ContainerMoveOutcome::RequiresTilingContainer;
        }
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return ContainerMoveOutcome::Failed;
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return ContainerMoveOutcome::Failed;
        };
        let Some(target_display) = resolve_display_target(&displays, &focus_display.id, &target)
        else {
            return ContainerMoveOutcome::NoNeighbour;
        };
        // A display showing a native fullscreen Space does not take over
        // (multi-display spec §6.1/§6.3). Refuse before resolving the moving
        // container or touching the platform: the fullscreen picture must not
        // gain a tiled window, and Space membership, frame, Focus Owner and
        // follow state stay untouched. Ticket 07 reuses this outcome name.
        if current_space_is_fullscreen(&target_display) {
            return ContainerMoveOutcome::TargetSpaceFullscreen;
        }
        let Some(space) = target_display.current_space else {
            return ContainerMoveOutcome::Failed;
        };
        let Some(container_id) = self.focused_container_id_for(focus) else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        let Some(moving_window_id) = focus.tiling_window_id() else {
            return ContainerMoveOutcome::NoFocusedContainer;
        };
        // Tiling ContainerID is a temporary Spine node identity and can repeat
        // across Known Spaces; display moves identify the source by its window.
        let Some(source_space) = self.spaces.window_space(moving_window_id) else {
            return ContainerMoveOutcome::Failed;
        };
        self.move_focused_container_to_resolved_space(
            container_id,
            moving_window_id,
            source_space,
            spool_domain::ResolvedSpaceTarget {
                display: target_display,
                space,
            },
            focus_display,
            follow,
        )
    }

    fn move_focused_container_to_resolved_space(
        &mut self,
        container_id: ContainerId,
        moving_window_id: LogicalWindowId,
        source_space: spool_domain::SpaceId,
        target: spool_domain::ResolvedSpaceTarget,
        source_display: DisplayInfo,
        follow: bool,
    ) -> ContainerMoveOutcome {
        if source_space == target.space {
            return ContainerMoveOutcome::Noop;
        }
        let Some(window_ids) = self.spaces.container_window_ids(source_space, container_id) else {
            return ContainerMoveOutcome::Failed;
        };
        if window_ids.is_empty() {
            return ContainerMoveOutcome::Failed;
        }
        let surfaces = window_ids
            .iter()
            .filter_map(|logical| self.active_surface(*logical))
            .collect::<Vec<_>>();
        let readback =
            self.dispatch_space_move_and_readback(&surfaces, Some(source_space), target.space);
        match readback.dispatch {
            WindowSpaceMoveOutcome::Unsupported => return ContainerMoveOutcome::Unsupported,
            WindowSpaceMoveOutcome::Failed => return ContainerMoveOutcome::Failed,
            WindowSpaceMoveOutcome::Dispatched | WindowSpaceMoveOutcome::Indeterminate => {}
        }
        if !readback.confirmed {
            if readback.observed > 0 {
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                self.spaces.ensure_space(target.space);
                self.sync_visible_spaces(false);
                return ContainerMoveOutcome::Partial;
            }
            return ContainerMoveOutcome::Failed;
        }
        if let Err(rejection) = self.commit_confirmed_container_move(
            source_space,
            target.space,
            container_id,
            &target.display,
        ) {
            self.report_error(
                "container move commit failed",
                format!(
                    "confirmed platform membership did not match engine container: {rejection:?}"
                ),
            );
            return ContainerMoveOutcome::Failed;
        }
        for window_id in &window_ids {
            // The container lands in another Space (ADR-0024).
            self.standins.retire(*window_id);
        }
        if follow {
            if self
                .switch_display_to_space(target.space, &target.display)
                .is_err()
            {
                self.scheduler
                    .mark_dirty(spool_domain::DirtyReason::SpaceChanged);
                return ContainerMoveOutcome::MovedFollowFailed;
            }
            let Some(surface) = self.active_surface(moving_window_id) else {
                self.restore_follow_source(source_space, &source_display);
                return ContainerMoveOutcome::MovedFollowFailed;
            };
            if !self.verify_window_in_confirmed_space(
                surface,
                target.space,
                "followed container activation refused",
            ) {
                self.restore_follow_source(source_space, &source_display);
                return ContainerMoveOutcome::MovedFollowFailed;
            }
            if let Err(error) = self.writer.activate(surface) {
                self.report_window_error(
                    "followed container activation refused",
                    surface,
                    error.to_string(),
                );
                self.restore_follow_source(source_space, &source_display);
                return ContainerMoveOutcome::MovedFollowFailed;
            }
        }
        self.sync_visible_spaces(true);
        // A cross-display move names the display it landed on (spec scene 6).
        // A same-display Space move answers a question the user did not ask,
        // so it stays silent.
        if target.display.id != source_display.id {
            // The ids differ, so another display is present by definition.
            self.announce_display_toast(&target.display, true);
        }
        ContainerMoveOutcome::Moved
    }

    /// Dispatch one Space move and wait until the live read confirms it.
    ///
    /// The single settle/readback loop behind the container command, rule
    /// follow and `rules undo` (ADR-0013). `source_space = None` only checks
    /// that the target Space is present.
    pub(in crate::engine_host) fn dispatch_space_move_and_readback(
        &self,
        window_ids: &[WindowId],
        source_space: Option<spool_domain::SpaceId>,
        target_space: spool_domain::SpaceId,
    ) -> SpaceMoveReadback {
        let dispatch = self.desktop.move_windows_to_space(window_ids, target_space);
        if matches!(
            dispatch,
            WindowSpaceMoveOutcome::Unsupported | WindowSpaceMoveOutcome::Failed
        ) {
            return SpaceMoveReadback {
                dispatch,
                observed: 0,
                confirmed: false,
            };
        }
        let deadline = Instant::now() + container_move_settle_timeout();
        loop {
            let observed = window_ids
                .iter()
                .filter(|window_id| {
                    self.desktop
                        .spaces_of_window(**window_id)
                        .ok()
                        .flatten()
                        .is_some_and(|spaces| {
                            spaces.contains(&target_space)
                                && source_space.is_none_or(|source| !spaces.contains(&source))
                        })
                })
                .count();
            if observed == window_ids.len() {
                return SpaceMoveReadback {
                    dispatch,
                    observed,
                    confirmed: true,
                };
            }
            if Instant::now() >= deadline {
                return SpaceMoveReadback {
                    dispatch,
                    observed,
                    confirmed: false,
                };
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
