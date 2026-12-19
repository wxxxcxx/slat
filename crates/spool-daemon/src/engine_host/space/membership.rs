use super::*;
impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Reconciles one Visible Space's membership against the live snapshot.
    ///
    /// Returns whether the space's settled layout is deferred to the next
    /// reconcile (item #131 Fix C): the pass removed at least one tiling
    /// member while its origin cannot begin an animation, so the reflow the
    /// removal owes is left to the next pass, which runs with the `WindowGone`
    /// origin the mark below schedules. Writing the survivors here would
    /// spend the fill instantly — the exact lagged-removal behavior the fix
    /// removes (diag-131b: an `ApplicationActivated` pass wrote the fill with
    /// `may_begin=false` 4.2s after the close).
    pub(in crate::engine_host) fn reconcile_membership(
        &mut self,
        current_space: spool_domain::SpaceId,
        display: &DisplayInfo,
        inventory: &[DisplayInfo],
        origin: spool_domain::PassOrigin,
    ) -> Result<bool, String> {
        self.apply_window_rules(display);
        let current_windows =
            self.current_managed_live_windows(current_space, display, inventory)?;
        let current_surfaces = current_windows
            .iter()
            .map(|window| window.id())
            .collect::<BTreeSet<_>>();
        let now = Instant::now();
        // Refresh every already-bound surface's transient tab-group token.
        // Losing the token (for example the last tab collapsing the tab bar)
        // only clears it: the logical id and its slot stay exactly as they are.
        for window in &current_windows {
            if let Some(logical) = self.identity.logical_id_for_surface(window.id()) {
                self.identity
                    .update_tab_group_hash(logical, window.tab_group_hash);
            }
        }
        // A new surface carrying a known `(pid, tab_group_hash)` is the same
        // native tab window showing on its current surface: rebind it before
        // registering anything so the old off-screen surface's logical id is
        // reused and no extra slot is inserted. A focus event that arrived
        // before the inventory may have registered the new surface as its own
        // unmanaged logical window; the handover folds that registration back
        // into the managed window instead of treating it as a real new window.
        let managed_before = self.spaces.managed_window_ids();
        for window in &current_windows {
            let bound = self.identity.logical_id_for_surface(window.id());
            if bound.is_some_and(|logical| managed_before.contains(&logical)) {
                continue;
            }
            let Some(tab_group_hash) = window.tab_group_hash else {
                continue;
            };
            let Some(logical) = self.identity.find_unique_by_tab_group(
                window.window.pid,
                tab_group_hash,
                window.id(),
            ) else {
                continue;
            };
            if bound == Some(logical) {
                continue;
            }
            let old_off_screen = self
                .active_surface(logical)
                .is_none_or(|old| !current_surfaces.contains(&old));
            if old_off_screen {
                self.rebind_native_tab_surface(logical, window.id(), Some(tab_group_hash), now);
            }
        }
        for window in &current_windows {
            if self.identity.is_retired_surface(window.id()) {
                continue;
            }
            if self.identity.logical_id_for_surface(window.id()).is_some() {
                continue;
            }
            let logical = self.resolve_surface(window.id(), window.window.pid);
            self.identity
                .update_tab_group_hash(logical, window.tab_group_hash);
        }
        let current_logical = current_windows
            .iter()
            .filter_map(|window| self.logical_for_surface(window.id()))
            .collect::<Vec<_>>();
        let current_ids = current_logical.iter().copied().collect::<BTreeSet<_>>();
        let all_open = self
            .desktop
            .windows(WindowFilterOptions::all(), None)
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter(crate::debug_seam::system_probe_allows_window)
            .collect::<Vec<_>>();
        let mut all_open_ids = BTreeSet::new();
        for window in &all_open {
            // A retired surface is the old side of a native tab handover: it
            // must never come back as a fresh logical window of its own.
            if self.identity.is_retired_surface(window.id) {
                continue;
            }
            all_open_ids.insert(self.resolve_surface(window.id, window.pid));
        }
        let all_open_live = self
            .desktop
            .live_windows(&all_open.iter().map(|window| window.id).collect::<Vec<_>>())
            .into_iter()
            .filter_map(|(window_id, read)| {
                self.logical_for_surface(window_id)
                    .map(|logical| (logical, read))
            })
            .collect::<HashMap<_, _>>();
        let managed_before_all = self.spaces.managed_window_ids();
        let managed_before = self
            .spaces
            .window_ids_for_space(current_space)
            .into_iter()
            .collect::<BTreeSet<_>>();
        // A window that is now current cannot linger in another Known Space,
        // in that Space's Window Chain or in its Floating Layer. Forget the
        // whole batch after snapshotting each Space's original slots.
        self.mark_displaced_background_spaces(&current_logical, current_space, inventory);
        self.forget_windows_from_other_spaces_and_dismiss(&current_logical, current_space);
        let focus = self
            .spaces
            .focus_in_space(current_space, self.focus_event());
        let encoded = current_windows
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
        let missing = managed_before
            .difference(&current_ids)
            .copied()
            .collect::<Vec<_>>();
        let mut removals = Vec::new();
        let mut moves = Vec::new();
        let mut readable_missing = Vec::new();
        for window_id in missing {
            if !all_open_ids.contains(&window_id) {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), window_id.0.to_string());
                self.diagnostics.report(DiagnosticEvent::new(
                    spool_domain::DiagnosticLevel::Fault,
                    "window in tree is no longer open",
                    fields,
                    BTreeMap::new(),
                ));
                removals.push(window_id);
                continue;
            }
            // A rule move owns this membership until its readback commits or
            // its bounded retry fails. Without this, the pass that observes
            // the platform move would strip the window from its source Space
            // before the rule can commit the engine side (ADR-0013).
            if self.rule_move_in_flight(window_id) {
                continue;
            }
            readable_missing.push(window_id);
        }
        let readable_surfaces = readable_missing
            .iter()
            .filter_map(|logical| self.active_surface(*logical))
            .collect::<Vec<_>>();
        let mut missing_live = self
            .desktop
            .live_windows(&readable_surfaces)
            .into_iter()
            .filter_map(|(window_id, read)| {
                self.logical_for_surface(window_id)
                    .map(|logical| (logical, read))
            })
            .collect::<HashMap<_, _>>();
        // Item #131 Fix C: which of this Space's tiling members the pass is
        // about to remove. The chain shrinks here, so the survivors' slots
        // reflow — the reflow must animate (#131), which needs a pass whose
        // origin may begin a flight. A snapshot lag can postpone the
        // removal past the real WindowVanished pass, so this pass's own
        // origin is not the removal's origin; judge it, don't assume it.
        let current_chain_before = self
            .spaces
            .view(current_space)
            .map(|view| view.window_chain().window_ids())
            .unwrap_or_default();
        let mut tiling_removals = Vec::new();
        for window_id in readable_missing {
            let live = match missing_live.remove(&window_id) {
                Some(Ok(live)) => live,
                Some(Err(error)) => {
                    if let Some(surface) = self.active_surface(window_id) {
                        self.report_window_error(
                            "window fact unreadable",
                            surface,
                            error.to_string(),
                        );
                    }
                    continue;
                }
                None => continue,
            };
            let Some(live) = live else {
                removals.push(window_id);
                continue;
            };
            if !live.is_layout_writable() {
                removals.push(window_id);
                continue;
            }
            let Some(surface) = self.active_surface(window_id) else {
                removals.push(window_id);
                continue;
            };
            match self.desktop.spaces_of_window(surface) {
                Ok(Some(spaces))
                    if spool_domain::visible_space_for_window(inventory, &spaces)
                        == Some(current_space) => {}
                // A window that left this Space joins the one Visible Space
                // its live membership names, never `spaces.first()`: a Space
                // transition can report the source first. With no Visible
                // Space claiming it, the first listed Space keeps its slot in
                // the background chain, which the initialized-Space pass then
                // finds if it already exists.
                Ok(Some(spaces)) => {
                    let was_floating = self.spaces.is_floating_container(window_id)
                        // A readable read that says this window cannot tile
                        // sends it to the target's Floating Layer, not a Slot.
                        // Inserting it into the chain here would grow the chain
                        // around a window a later classification demotes, which
                        // is the chain length change RM-RECON-001 depends on. A
                        // read without AX facts keeps the old chain behaviour:
                        // ADR-0032 says a failed read is not a decision.
                        || (live.has_accessibility_facts() && !live.is_tiling_eligible());
                    let target = spool_domain::visible_space_for_window(inventory, &spaces)
                        .or_else(|| spaces.first().copied());
                    if let Some(target_space) = target {
                        moves.push((window_id, target_space, was_floating));
                    }
                    removals.push(window_id);
                }
                Ok(None) => {
                    removals.push(window_id);
                }
                Err(error) => {
                    if let Some(surface) = self.active_surface(window_id) {
                        self.report_window_error(
                            "window Space membership unreadable",
                            surface,
                            error.to_string(),
                        );
                    }
                }
            }
        }
        if !removals.is_empty() {
            // The chain-membership check happens before the removal: after it
            // the window is gone from every layer and `is_floating_container`
            // can no longer tell a floating departure from a tiling one.
            tiling_removals = removals
                .iter()
                .copied()
                .filter(|window_id| {
                    !self.spaces.is_floating_container(*window_id)
                        && current_chain_before.contains(window_id)
                })
                .collect();
            self.spaces
                .remove_windows_from_space(current_space, &removals);
        }
        // Item #131 Fix C: a tiling member left the chain in a pass whose
        // origin cannot begin an animation. Mark `WindowVanished` so the next
        // tick re-runs the layout with the `WindowGone` origin and the
        // survivors animate into the freed space — the intent the lagged
        // removal otherwise loses to an instant Background write. The
        // animatable origins (Command, Reconcile, DisplayReflow, WindowGone)
        // already animate this pass, so their fills are not deferred twice;
        // a floating departure reflows nothing and marks nothing.
        let layout_deferred = !tiling_removals.is_empty() && !origin.begins_layout_animation();
        if layout_deferred {
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::WindowVanished);
        }
        for (window_id, target_space, was_floating) in moves {
            self.mark_background_space_dirty(target_space, inventory);
            // The window changed Space (ADR-0024): move the stand-in directly
            // first; fallback retires it (Item 211 silent disappearance).
            if target_space != current_space
                && !self.move_standin_for_space_change(
                    window_id,
                    Some(current_space),
                    target_space,
                    "window changed Space",
                )
            {
                self.retire_standin_for_space_move(window_id, current_space, target_space);
            }
            if was_floating {
                self.spaces
                    .insert_floating_into_space(target_space, window_id);
            } else {
                // The layout this window joins belongs to the display showing
                // the target Space, not the one that just lost it (§2.3).
                let bounds = spool_domain::owner_display(inventory, target_space)
                    .map(|owner| owner.visible_frame)
                    .unwrap_or(display.visible_frame);
                let target_focus = self
                    .spaces
                    .focus_owner_for_space(target_space, self.focus_event());
                self.spaces
                    .insert_into_space(target_space, window_id, bounds, target_focus);
            }
        }
        // Closed windows leave every parked Space tree; a window whose Space
        // read fails is retained and diagnosed rather than treated as empty.
        let initialized_spaces_now = self.spaces.known_spaces();
        for space in initialized_spaces_now.iter().copied() {
            let ids = self.spaces.window_ids_for_space(space);
            let mut removals = Vec::new();
            let mut floating_moves = Vec::new();
            for window_id in ids {
                if !all_open_ids.contains(&window_id) {
                    removals.push(window_id);
                    continue;
                }
                if self.rule_move_in_flight(window_id) {
                    continue;
                }
                match all_open_live.get(&window_id) {
                    Some(Ok(Some(live)))
                        if !(if space == current_space {
                            live.is_layout_writable()
                        } else {
                            live.is_layout_writable_ignoring_on_screen()
                        }) =>
                    {
                        removals.push(window_id);
                        continue;
                    }
                    Some(Err(error)) => {
                        if let Some(surface) = self.active_surface(window_id) {
                            self.report_window_error(
                                "window fact unreadable",
                                surface,
                                error.to_string(),
                            );
                        }
                        continue;
                    }
                    Some(Ok(None)) => {
                        removals.push(window_id);
                        continue;
                    }
                    Some(Ok(Some(_))) | None => {}
                }
                let Some(surface) = self.active_surface(window_id) else {
                    removals.push(window_id);
                    continue;
                };
                match self.desktop.spaces_of_window(surface) {
                    Ok(Some(spaces)) => {
                        let visible_target =
                            spool_domain::visible_space_for_window(inventory, &spaces);
                        let belongs = match visible_target {
                            Some(target) => target == space,
                            // No Visible Space claims it, so an initialized
                            // background Space keeps the window it holds.
                            None => spaces.contains(&space),
                        };
                        if belongs {
                            continue;
                        }
                        let was_floating = self.spaces.is_floating_container(window_id);
                        let target = visible_target
                            .filter(|target| initialized_spaces_now.contains(target))
                            .or_else(|| {
                                spaces
                                    .iter()
                                    .copied()
                                    .find(|candidate| initialized_spaces_now.contains(candidate))
                            });
                        if was_floating && let Some(target_space) = target {
                            floating_moves.push((window_id, target_space));
                        }
                        removals.push(window_id);
                    }
                    Ok(None) => {
                        removals.push(window_id);
                    }
                    Err(error) => {
                        if let Some(surface) = self.active_surface(window_id) {
                            self.report_window_error(
                                "window Space membership unreadable",
                                surface,
                                error.to_string(),
                            );
                        }
                    }
                }
            }
            if !removals.is_empty() {
                self.spaces.remove_windows_from_space(space, &removals);
                self.mark_background_space_dirty(space, inventory);
            }
            for (window_id, target_space) in floating_moves {
                self.spaces
                    .insert_floating_into_space(target_space, window_id);
                self.mark_background_space_dirty(target_space, inventory);
            }
        }
        // Global membership reconcile also catches windows that appeared or
        // moved into an already-initialized but currently invisible Space.
        // It mutates the retained tree and marks background UserDesktop
        // Spaces dirty for instant pre-layout; FullscreenApp, Other and
        // visible Spaces are never background-pre-laid out.
        let initialized = self.spaces.known_spaces();
        if !initialized.is_empty() {
            for window in &all_open {
                if self.identity.is_retired_surface(window.id) {
                    continue;
                }
                let Some(logical) = self.logical_for_surface(window.id) else {
                    continue;
                };
                let Some(Ok(Some(live))) = all_open_live.get(&logical) else {
                    continue;
                };
                if !live.is_layout_writable() {
                    continue;
                }
                // A rule-ignored window is deliberately unmanaged. This
                // membership pass runs outside the current Space's reconcile
                // and would otherwise re-insert it into the Chain.
                let Some(logical) = self.logical_for_surface(window.id) else {
                    continue;
                };
                if self.spaces.rule_class_override(logical) == Some(WindowClass::Ignored) {
                    continue;
                }
                if !live.is_standard_window() || !live.is_resizable {
                    continue;
                }
                let Ok(Some(spaces)) = self.desktop.spaces_of_window(window.id) else {
                    continue;
                };
                let visible_target = spool_domain::visible_space_for_window(inventory, &spaces);
                for target_space in spaces.into_iter().filter(|space| {
                    initialized.contains(space)
                        && visible_target.is_none_or(|target| target == *space)
                }) {
                    if self.spaces.contains_window_in_space(target_space, logical) {
                        continue;
                    }
                    if self.spaces.is_floating_container(logical) {
                        self.spaces
                            .insert_floating_into_space(target_space, logical);
                        self.mark_background_space_dirty(target_space, inventory);
                        continue;
                    }
                    let bounds = spool_domain::owner_display(inventory, target_space)
                        .map(|owner| owner.visible_frame)
                        .unwrap_or(display.visible_frame);
                    let target_focus = self
                        .spaces
                        .focus_owner_for_space(target_space, self.focus_event());
                    self.spaces
                        .insert_into_space(target_space, logical, bounds, target_focus);
                    self.mark_background_space_dirty(target_space, inventory);
                }
            }
        }
        let managed_now = self.spaces.managed_window_ids();
        for logical in managed_before_all {
            if !managed_now.contains(&logical) && !all_open_ids.contains(&logical) {
                self.forget_closed_identity(logical);
            }
        }
        // Decisions and class overrides live exactly as long as the engine
        // still manages the window. The platform inventory is Space-scoped
        // and can miss a window the rule just moved to a background Space
        // (ADR-0034), so absence is judged after this pass's engine removals
        // and against the engine roster as well as the inventory.
        self.retain_rule_ledgers(&all_open_ids);
        let managed_ids = self.spaces.managed_window_ids();
        let managed_surfaces = managed_ids
            .iter()
            .filter_map(|logical| self.active_surface(*logical))
            .collect::<Vec<_>>();
        self.observe_managed_applications(&managed_surfaces);
        Ok(layout_deferred)
    }
}
