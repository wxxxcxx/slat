use super::*;
use slat_domain::{OffSpaceWindowFacts, PassOrigin, WindowLimits, fill_missing_sizes};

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

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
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
                return self.announce_container_move_outcome(ContainerMoveOutcome::Failed);
            }
        };
        let Some(focus_display) = self.focus_display(&displays) else {
            return self.announce_container_move_outcome(ContainerMoveOutcome::Failed);
        };
        let Some(resolved) = resolve_space_target(&displays, &focus_display.id, &target) else {
            if let SpaceTarget::Index(index) = &target {
                self.report_space_index_out_of_range(&focus_display, *index);
            }
            self.announce_space_target_unavailable(&target);
            return ContainerMoveOutcome::Failed;
        };
        let outcome = if resolved.display.spaces.as_ref().is_some_and(|spaces| {
            spaces
                .iter()
                .any(|s| s.id == resolved.space && s.kind == slat_domain::SpaceType::FullscreenApp)
        }) {
            ContainerMoveOutcome::TargetSpaceFullscreen
        } else if let Some((container_id, moving_window_id, source_space)) =
            self.resolve_focused_move_source()
        {
            self.move_focused_container_to_resolved_space(
                container_id,
                moving_window_id,
                source_space,
                resolved,
                focus_display,
                follow,
            )
        } else {
            ContainerMoveOutcome::NoFocusedContainer
        };
        self.announce_container_move_outcome(outcome)
    }

    fn resolve_focused_move_source(&mut self) -> Option<(ContainerId, LogicalWindowId, SpaceId)> {
        let focus = self.resolve_command_focus(&EngineCommand::Swap(FocusDirection::Right))?;
        let container_id = self.focused_container_id_for(focus)?;
        let window_id = focus
            .tiling_window_id()
            .or_else(|| focus.floating_window_id())?;
        let source_space = self.spaces.window_space(window_id)?;
        Some((container_id, window_id, source_space))
    }

    /// Mark a non-visible `UserDesktop` target Space dirty and seed the moved
    /// windows' latest known AX facts for its instant pre-layout pass. Returns
    /// whether the target is visible (including unreadable inventory, which
    /// must never be treated as hidden).
    pub(in crate::engine_host) fn mark_moved_windows_background_prelayout(
        &mut self,
        windows: &[LogicalWindowId],
        source_space: slat_domain::SpaceId,
        target_space: slat_domain::SpaceId,
        captured_facts: &BTreeMap<WindowId, OffSpaceWindowFacts>,
    ) -> bool {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                return true;
            }
        };
        let visible = displays
            .iter()
            .filter_map(|display| display.current_space)
            .collect::<BTreeSet<_>>();
        if visible.is_empty() || visible.contains(&target_space) {
            return true;
        }
        for logical in windows {
            let Some(surface) = self.active_surface(*logical) else {
                continue;
            };
            let facts = captured_facts
                .get(&surface)
                .cloned()
                .or_else(|| self.moved_window_ax_facts(source_space, surface));
            if let Some(facts) = facts {
                self.bg_pipeline
                    .seed_hydrated_facts(target_space, surface, facts);
            }
        }
        self.mark_background_space_dirty(target_space, &displays);
        false
    }

    pub(in crate::engine_host) fn moved_window_ax_facts(
        &self,
        source_space: slat_domain::SpaceId,
        surface: WindowId,
    ) -> Option<OffSpaceWindowFacts> {
        let live = match self.desktop.live_window(surface) {
            Ok(Some(live)) => Some(live),
            Ok(None) => None,
            Err(error) => {
                self.report_window_error(
                    "moved window AX facts unreadable for background pre-layout",
                    surface,
                    error.to_string(),
                );
                None
            }
        };
        if let Some(live) = &live
            && !live.has_accessibility_facts()
        {
            match self
                .desktop
                .off_space_window_facts(live.window.pid, surface)
            {
                Ok(Some(mut facts)) => {
                    if facts.min_size.is_none() || facts.max_size.is_none() {
                        match self.desktop.size_limits(surface) {
                            Ok(limits) => {
                                fill_missing_sizes(&mut facts.min_size, &mut facts.max_size, limits)
                            }
                            Err(error) => self.report_window_error(
                                "moved window size limits unreadable for background pre-layout",
                                surface,
                                error.to_string(),
                            ),
                        }
                    }
                    return Some(facts);
                }
                Ok(None) => {}
                Err(error) => {
                    self.report_window_error(
                        "moved window off-Space AX facts unreadable for background pre-layout",
                        surface,
                        error.to_string(),
                    );
                }
            }
        }
        if let Some(live) = live {
            let limits = match self.desktop.size_limits(surface) {
                Ok(limits) => limits,
                Err(error) => {
                    self.report_window_error(
                        "moved window size limits unreadable for background pre-layout",
                        surface,
                        error.to_string(),
                    );
                    WindowLimits::unknown()
                }
            };
            return Some(OffSpaceWindowFacts {
                role: Some("AXWindow".into()),
                subrole: live.subrole,
                min_size: limits.min_size(),
                max_size: limits.max_size(),
                title: live.title,
                frame: live
                    .frame
                    .or_else(|| self.desktop.window_server_frame(surface)),
                has_titlebar: live.has_titlebar,
                is_resizable: live.is_resizable,
                is_minimized: live.is_minimized,
                is_full_screen: live.is_full_screen,
            });
        }
        self.bg_pipeline
            .hydrated_facts(source_space, surface)
            .cloned()
    }

    pub(crate) fn move_focused_container_to_display(
        &mut self,
        target: DisplayTarget,
        follow: bool,
    ) -> ContainerMoveOutcome {
        let outcome = self.move_focused_container_to_display_inner(target, follow);
        self.announce_container_move_outcome(outcome)
    }

    fn move_focused_container_to_display_inner(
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
            slat_domain::ResolvedSpaceTarget {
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
        source_space: slat_domain::SpaceId,
        target: slat_domain::ResolvedSpaceTarget,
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
        // Capture AX facts while the snapshot generation is still readable:
        // the move itself invalidates it before any post-move read could run.
        // Only a non-followed background target consumes an instant pre-layout
        // seed; a followed move lays out `target.space` visibly with animation.
        let captured_facts = if follow || self.space_is_visible(target.space) != Some(false) {
            BTreeMap::new()
        } else {
            surfaces
                .iter()
                .filter_map(|surface| {
                    self.moved_window_ax_facts(source_space, *surface)
                        .map(|facts| (*surface, facts))
                })
                .collect::<BTreeMap<_, _>>()
        };
        // A same-display follow switch turns `source_space` into a background
        // Space before `sync_visible_spaces_with_origin` runs; pre-capture the
        // remaining tiled windows so background pre-layout closes the gap.
        let source_remaining_facts = if follow && target.display.id == source_display.id {
            self.spaces
                .view(source_space)
                .map(|view| view.window_chain().window_ids())
                .unwrap_or_default()
                .into_iter()
                .filter(|id| !window_ids.contains(id))
                .filter_map(|id| self.active_surface(id))
                .filter_map(|surface| {
                    self.moved_window_ax_facts(source_space, surface)
                        .map(|facts| (surface, facts))
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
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
                    .mark_dirty(slat_engine::DirtyReason::SpaceChanged);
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
        // A confirmed move into a background UserDesktop Space bypasses
        // membership reconcile, so seed AX facts and mark it for instant
        // pre-layout when staying on the source Space. A `follow` move
        // immediately switches to `target.space` and animates it visibly.
        let target_visible = if follow {
            true
        } else {
            self.mark_moved_windows_background_prelayout(
                &window_ids,
                source_space,
                target.space,
                &captured_facts,
            )
        };
        for window_id in &window_ids {
            let _ = self.standins.relocate_for_space_change(
                *window_id,
                None,
                target.space,
                "window moved to target Space",
                !target_visible,
                false,
            );
        }
        if follow {
            if self
                .switch_display_to_space(target.space, &target.display)
                .is_err()
            {
                self.scheduler
                    .mark_dirty(slat_engine::DirtyReason::SpaceChanged);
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
            if target.display.id == source_display.id {
                for (remaining_surface, facts) in source_remaining_facts {
                    self.bg_pipeline
                        .seed_hydrated_facts(source_space, remaining_surface, facts);
                }
                if let Ok(displays) = self.desktop.displays() {
                    self.mark_background_space_dirty(source_space, &displays);
                }
            }
        }
        self.sync_visible_spaces_with_origin(true, PassOrigin::Command);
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
        source_space: Option<slat_domain::SpaceId>,
        target_space: slat_domain::SpaceId,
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
            // Bounded IO readback wait (C-group), not a self-scheduled timer:
            // the Space move is an async OS operation and the RPC contract
            // requires its synchronous outcome.
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
