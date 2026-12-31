use super::*;

/// One visible-Space sync. `visible` is `None` when the Space inventory itself
/// could not be read.
struct VisibleSpaceSync {
    visible: Option<Vec<(slat_domain::SpaceId, DisplayInfo)>>,
    outcome: ReconcileSyncOutcome,
}

/// What one reconcile pass achieved. Counting the pass as completed and
/// scheduling a membership retry are two separate questions (ADR-0032
/// constraint 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) enum ReconcileSyncOutcome {
    /// Every fact the pass needed was readable. Only this outcome is a
    /// completed reconcile.
    Complete,
    /// The visible-Space inventory could not be read: a display read failed,
    /// or no display reported a current Space. No membership fact was read,
    /// and this is a stable failure the display/Space event sources own, so it
    /// never asks for a membership retry.
    VisibleSpacesUnreadable,
    /// The Space inventory was read but at least one membership read failed.
    /// The caller must schedule a retry.
    MembershipUnreadable,
}

impl ReconcileSyncOutcome {
    pub(in crate::engine_host) fn is_complete(self) -> bool {
        matches!(self, Self::Complete)
    }

    fn needs_membership_retry(self) -> bool {
        matches!(self, Self::MembershipUnreadable)
    }
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Reconcile every Visible Space and, when a membership read failed, leave
    /// a retry mark for the next engine loop. `origin` is the layout pass's
    /// fact data: Manual Reconcile and display reflow animate their changed
    /// windows, every other reconcile keeps the instant semantics.
    pub(in crate::engine_host) fn sync_windows(
        &mut self,
        origin: slat_domain::PassOrigin,
    ) -> ReconcileSyncOutcome {
        let outcome = self.sync_windows_once(origin);
        self.schedule_membership_retry(outcome);
        outcome
    }

    /// One sync attempt. It does not mark a retry, so a caller that retries
    /// within its own budget (Manual Reconcile) does not leave a stale mark
    /// behind when a later attempt succeeds.
    pub(in crate::engine_host) fn sync_windows_once(
        &mut self,
        origin: slat_domain::PassOrigin,
    ) -> ReconcileSyncOutcome {
        if !self.facts.effective_tiling_enabled() || !self.desktop_io_enabled || e2e_empty_desktop()
        {
            return ReconcileSyncOutcome::Complete;
        }
        // A full sync may have changed layouts or window visibility; force the
        // next tick's overlay reveal probe rather than trusting its memo.
        self.mark_overlay_reveal_probe_dirty();
        let Some(sync) = self.sync_visible_spaces_with_snapshot_pipeline(true, origin) else {
            return ReconcileSyncOutcome::Complete;
        };
        if let Some(visible) = sync.visible {
            self.reconcile_standin_spaces(&visible);
        }
        sync.outcome
    }

    pub(in crate::engine_host) fn sync_visible_spaces(&mut self, apply_layout: bool) {
        self.sync_visible_spaces_with_origin(apply_layout, slat_domain::PassOrigin::Background);
    }

    pub(in crate::engine_host) fn sync_visible_spaces_with_origin(
        &mut self,
        apply_layout: bool,
        origin: slat_domain::PassOrigin,
    ) {
        let outcome = self
            .sync_visible_spaces_with_snapshot_pipeline(apply_layout, origin)
            .map_or(ReconcileSyncOutcome::Complete, |sync| sync.outcome);
        self.schedule_membership_retry(outcome);
    }

    /// Ask the next engine loop to retry only a failed membership read. An
    /// unreadable display inventory is left to the display/Space event
    /// sources; scheduling it here would reconcile a stable failure (locked
    /// screen, lost permission) on every generation.
    pub(in crate::engine_host) fn schedule_membership_retry(
        &mut self,
        outcome: ReconcileSyncOutcome,
    ) {
        if outcome.needs_membership_retry() {
            self.defer_reconcile_retry();
        }
    }

    /// Schedule one more reconcile because a membership read failed. This is
    /// not a timer: the next engine loop's `prepare_window_snapshot` gate
    /// decides when the retry can actually read the facts.
    pub(in crate::engine_host) fn defer_reconcile_retry(&mut self) {
        self.scheduler
            .mark_dirty(slat_engine::DirtyReason::ReconcileFactsUnreadable);
    }

    fn sync_visible_spaces_with_snapshot_pipeline(
        &mut self,
        apply_layout: bool,
        origin: slat_domain::PassOrigin,
    ) -> Option<VisibleSpaceSync> {
        if !self.desktop_io_enabled {
            return None;
        }
        self.desktop.ensure_window_snapshot();
        let sync = self.sync_visible_spaces_with_snapshot(apply_layout, origin);
        self.desktop.commit_window_snapshot();
        self.report_window_limits_availability();
        Some(sync)
    }

    /// Record once per daemon that Accessibility cannot answer a window's size
    /// limits, so every `WindowLimits` on this host comes from the
    /// WindowServer's own constraint query.
    ///
    /// The layout fallback does not change: an unknown minimum still projects
    /// from the live frame (which can park the window as a Snapshot Proxy),
    /// and an unknown maximum is unbounded for that pass only. This line just
    /// makes the missing source visible when a window appears unresizable or
    /// degrades to a proxy.
    fn report_window_limits_availability(&mut self) {
        if self.window_limits_availability_reported
            || self.desktop.window_limits_availability()
                != slat_domain::WindowLimitsAvailability::WindowServerOnly
        {
            return;
        }
        self.window_limits_availability_reported = true;
        let mut fields = BTreeMap::new();
        // Attribute names stay inside slat-platform-macos; the daemon records only
        // the capability fact.
        fields.insert("missing".into(), "accessibility window size limits".into());
        fields.insert("source".into(), "WindowServer window constraints".into());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            slat_domain::DiagnosticLevel::Notice,
            WINDOW_LIMITS_UNAVAILABLE_MESSAGE,
            fields,
            BTreeMap::new(),
        ));
    }

    fn sync_visible_spaces_with_snapshot(
        &mut self,
        apply_layout: bool,
        origin: slat_domain::PassOrigin,
    ) -> VisibleSpaceSync {
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("visible display Spaces unreadable", error.to_string());
                // A display inventory read is not a membership read. Retrying
                // it belongs to the display/Space event sources; keeping it
                // out of the membership retry avoids a stable failure (locked
                // screen, lost permission) reconciling on every generation.
                // It is still not a completed pass: no membership fact was
                // read (ADR-0032 constraint 3).
                return VisibleSpaceSync {
                    visible: None,
                    outcome: ReconcileSyncOutcome::VisibleSpacesUnreadable,
                };
            }
        };
        // The display inventory is already in hand: keeping one resident Toast
        // window per display costs no extra system call on this refresh path.
        self.sync_toast_windows(&displays);
        let visible = self.visible_spaces_from(&displays);
        if visible.is_empty() {
            self.report_error(
                "visible display Spaces unreadable",
                "no display reported a current Space".into(),
            );
            return VisibleSpaceSync {
                visible: None,
                outcome: ReconcileSyncOutcome::VisibleSpacesUnreadable,
            };
        }

        let visible_space_ids = visible
            .iter()
            .map(|(space, _)| *space)
            .collect::<BTreeSet<_>>();
        // Discover windows on non-visible UserDesktop Spaces and queue them
        // for the budgeted background AX hydration pass.
        self.enqueue_background_space_windows(&displays, &visible_space_ids);
        // A native fullscreen Space is the system's own (spec §6.1/§6.2). The
        // pass still reconciles it so a window entering or leaving full screen
        // is unbound and rebound, but it never adopts or lays it out. Every
        // sibling display stays fully managed: a fullscreen Space is
        // per-display, so it must not pause the engine or freeze the other
        // display's layout (Q8). A pointer gesture belongs to an Owned Space, so
        // gesture cleanup uses the Owned set; the stand-in visibility and focus
        // disjointness checks keep using the full Visible set below.
        let owned_space_ids = visible
            .iter()
            .filter(|(_, display)| !slat_domain::current_space_is_fullscreen(display))
            .map(|(space, _)| *space)
            .collect::<BTreeSet<_>>();
        // Every Visible Space is about to be adopted in `BTreeMap` order, which
        // leaves the model on the last Space visited. Keep the current Space
        // from before the traversal so it cannot leave that residue behind
        // when the active display's Space cannot be read back (ADR-0032
        // constraint 1's boundary).
        let space_at_pass_start = self.spaces.current_space();
        self.cancel_pointer_interactions_not_visible(&owned_space_ids);
        // The same cancel semantics extend to layout transitions (ticket 06):
        // a transition whose window left the visible Spaces is resolved now —
        // landed on its newest target, or kept for reconcile convergence when
        // that write is refused — instead of animating a Space the user can no
        // longer see. This is the full Visible set, not the Owned subset: a
        // native fullscreen Space is visible, so its transitions keep
        // animating. An unreadable visibility read is not evidence that a
        // Space left, so nothing is interrupted on doubt.
        if !visible.is_empty() {
            self.interrupt_transitions_outside_visible_spaces(&visible_space_ids);
            // The same Visible-set rule for the frame timelines of animated
            // writes.
            self.retain_frame_animations_in_visible_spaces(&visible_space_ids);
        }
        let mut complete = true;
        for (space, display) in &visible {
            if owned_space_ids.contains(space) {
                complete &= self.adopt_space_if_needed(*space, display, &displays);
            }
            let membership = self.reconcile_membership(*space, display, &displays, origin);
            let layout_deferred = match membership {
                Ok(layout_deferred) => layout_deferred,
                Err(error) => {
                    self.report_error("reconcile read failed", error);
                    complete = false;
                    // An unreadable membership skips this Space's layout
                    // step entirely — the original guard this loop kept.
                    continue;
                }
            };
            // Item #131 Fix C: the pass just removed a tiling member while its
            // origin cannot animate. The fill this pass would write instantly
            // belongs to the next pass's WindowGone animation, so the layout
            // step stays off it (the mark is already in the scheduler).
            if apply_layout && owned_space_ids.contains(space) && !layout_deferred {
                self.apply_layout_for(display, origin);
            }
        }
        // Rule moves run after every Visible Space is classified: they need
        // the container identity the classifier produced, and they commit
        // engine membership only after live readback (ADR-0013).
        self.apply_pending_rule_actions(&displays, apply_layout);
        self.retain_managed_standins();
        self.refresh_standin_control_capabilities();
        self.sync_standin_visibility(&visible);
        // Processing several visible Spaces temporarily changes the model's
        // current tree. Restore the current Space before focus adoption, which
        // may then intentionally move to the focused display.
        self.restore_current_space_after_traversal(space_at_pass_start, &visible_space_ids);
        // The engine follows the last focus event to its Space after the
        // traversal restored the Space the pass started on. Focus itself is
        // never recorded: the event trace is the system's statement, and this
        // step only points the engine at it.
        self.adopt_focus_space(&visible_space_ids);
        // Multi-display reconciliation temporarily visits every visible
        // Space. Publish the complete Visible Space set after that traversal
        // and focus adoption are complete, so stale handles disappear even on
        // syncs that did not run a layout.
        self.present_visible_space_handles(&visible);
        self.present_current_interaction();
        VisibleSpaceSync {
            visible: Some(visible),
            outcome: if complete {
                ReconcileSyncOutcome::Complete
            } else {
                ReconcileSyncOutcome::MembershipUnreadable
            },
        }
    }

    /// Put the model back on a Space backed by a fact after visiting every
    /// Visible Space. The live report of the active display wins; the current
    /// Space from before the traversal is a remembered position, so it only
    /// applies while it is still Visible; the dedicated reader is the last
    /// fact and owns its own failure diagnostic. When no source answers, the
    /// model stays where the traversal left it (ADR-0032 constraints 1 and 3).
    ///
    /// The model is never restored onto a native fullscreen Space (spec §6.4):
    /// the active display may be showing one, but the engine must keep pointing
    /// at an Owned Space. Only that exclusion is added here — each source still
    /// decides on its own, so the existing tie between the live active-display
    /// report, the remembered Space, and the dedicated reader is unchanged.
    fn restore_current_space_after_traversal(
        &mut self,
        space_at_pass_start: Option<slat_domain::SpaceId>,
        visible_space_ids: &BTreeSet<slat_domain::SpaceId>,
    ) {
        let displays = self.desktop.displays().ok();
        let active_display_space = displays.as_deref().and_then(|displays| {
            displays
                .iter()
                .find(|display| display.is_active)
                .or_else(|| displays.first())
                .and_then(|display| display.current_space)
        });
        let not_fullscreen = |displays: Option<&[DisplayInfo]>, space: SpaceId| {
            !displays.is_some_and(|displays| slat_domain::space_is_fullscreen(displays, space))
        };
        let Some(space) = active_display_space
            .filter(|space| not_fullscreen(displays.as_deref(), *space))
            .or_else(|| {
                space_at_pass_start
                    .filter(|space| visible_space_ids.contains(space))
                    .filter(|space| not_fullscreen(displays.as_deref(), *space))
            })
            .or_else(|| {
                self.read_active_space()
                    .filter(|space| not_fullscreen(displays.as_deref(), *space))
            })
        else {
            return;
        };
        if self.spaces.current_space() != Some(space) {
            self.spaces.ensure_space(space);
            self.spaces.switch_space(space);
        }
    }

    pub(in crate::engine_host) fn visible_spaces(
        &self,
    ) -> Result<Vec<(slat_domain::SpaceId, DisplayInfo)>, String> {
        let displays = self.desktop.displays().map_err(|error| error.to_string())?;
        Ok(self.visible_spaces_from(&displays))
    }

    /// The Visible Space inventory implied by one display read.
    ///
    /// Split out so a reconcile pass derives its Visible Spaces and the display
    /// inventory adoption decides against from the same facts.
    pub(in crate::engine_host) fn visible_spaces_from(
        &self,
        displays: &[DisplayInfo],
    ) -> Vec<(slat_domain::SpaceId, DisplayInfo)> {
        let mut by_space: BTreeMap<slat_domain::SpaceId, DisplayInfo> = BTreeMap::new();
        for display in displays {
            let Some(space) = display.current_space else {
                continue;
            };
            let owner = slat_domain::owner_display(displays, space)
                .cloned()
                .unwrap_or_else(|| display.clone());
            by_space.insert(space, owner);
        }
        if by_space.is_empty()
            && let Some(space) = self.read_active_space()
            && let Some(display) = self.target_display()
        {
            by_space.insert(space, display);
        }
        by_space.into_iter().collect()
    }

    /// The display inventory adoption decides against immediately after a
    /// command activated `space` on `display`. The platform inventory can
    /// still report the Space being left, so this pins the pair the command
    /// just established instead of adopting against stale facts.
    pub(in crate::engine_host) fn inventory_after_space_activation(
        &self,
        space: slat_domain::SpaceId,
        display: &DisplayInfo,
    ) -> Vec<DisplayInfo> {
        let mut displays = self.desktop.displays().unwrap_or_default();
        if displays.is_empty() {
            displays.push(display.clone());
        }
        match displays
            .iter_mut()
            .find(|candidate| candidate.id == display.id)
        {
            Some(pinned) => {
                pinned.frame = display.frame;
                pinned.visible_frame = display.visible_frame;
                pinned.current_space = Some(space);
            }
            None => displays.push(DisplayInfo {
                current_space: Some(space),
                ..display.clone()
            }),
        }
        displays
    }

    /// Whether some display currently shows `space`. `None` means the display
    /// inventory was unreadable (including an inventory where no display
    /// reports a current Space), which must never be treated as hidden.
    pub(in crate::engine_host) fn space_is_visible(
        &self,
        space: slat_domain::SpaceId,
    ) -> Option<bool> {
        let displays = self.desktop.displays().ok()?;
        let visible = displays
            .iter()
            .filter_map(|display| display.current_space)
            .collect::<std::collections::BTreeSet<_>>();
        (!visible.is_empty()).then(|| visible.contains(&space))
    }

    pub(in crate::engine_host) fn read_active_space(&self) -> Option<slat_domain::SpaceId> {
        match self.desktop.active_space() {
            Ok(Some(space)) => Some(space),
            Ok(None) => {
                self.report_error(
                    "active Space unreadable",
                    "the active Space reader returned no Space".into(),
                );
                None
            }
            Err(error) => {
                self.report_error("active Space unreadable", error.to_string());
                None
            }
        }
    }

    /// Adopt a Visible Space on first visit. Returns false when its window set
    /// could not be read; the caller then treats the sync as incomplete and
    /// schedules the retry.
    pub(in crate::engine_host) fn adopt_space_if_needed(
        &mut self,
        active_space: slat_domain::SpaceId,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
    ) -> bool {
        // Stand-ins are transient windows tied to their own Space. Keep them
        // alive while switching so returning to a Space can reuse them; only
        // actual removal from the managed roster dismisses a stand-in.
        if self.spaces.current_space() != Some(active_space) {
            self.spaces.ensure_space(active_space);
            self.spaces.switch_space(active_space);
            self.report_state_transition("space changed", "space", active_space.0.to_string());
        }

        if self
            .spaces
            .tree_for_space(active_space)
            .is_some_and(|tree| !tree.all_window_ids().is_empty())
        {
            return true;
        }
        // Rules run before the first classification so a rule-floating or
        // ignored window earns no transient Chain membership or geometry
        // write on its first appearance.
        self.apply_window_rules(display);
        let live_windows = match self.current_managed_live_windows(active_space, display, inventory)
        {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error("first visit to Space unreadable", error);
                return false;
            }
        };
        for window in &live_windows {
            self.resolve_surface(window.id(), window.window.pid);
        }
        let logical = live_windows
            .iter()
            .filter_map(|window| self.logical_for_surface(window.id()))
            .collect::<Vec<_>>();
        self.forget_windows_from_other_spaces_and_dismiss(&logical, active_space);
        let focus = self.spaces.focus_in_space(active_space, self.focus_event());
        let encoded = live_windows
            .iter()
            .filter_map(|live| self.encoded_live_window(live))
            .collect::<Vec<_>>();
        let reconciled = self.facts.reconcile_live_windows(
            &mut self.spaces,
            &encoded,
            display.visible_frame,
            focus,
        );
        self.activate_restored_windows(reconciled);
        true
    }
}
