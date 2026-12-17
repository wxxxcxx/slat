use super::layout::arm_animation_guards;
use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Confirm the visible placements with a WindowServer bounds readback.
    ///
    /// This is the exit's cheap proof that its own writes reached the window
    /// server. The AX snapshot cannot serve here: the writes just invalidated
    /// it, and a full capture outlasts any latency the exit may spend.
    ///
    /// A mismatch only marks the scheduler dirty: the write was accepted and
    /// the application may still be applying the geometry, so it is not a
    /// deferred layout. An unreadable inventory is unverifiable, which is the
    /// one case the RPC reports as deferred.
    ///
    /// A window the pass wrote with animation intent is not judged here: its
    /// WindowServer bounds are mid-tween by construction, so the read would
    /// always "mismatch" and arm a spurious retry. Its bounded tween exemption
    /// (ADR-0044 §4) already hands the settled frame to the next reconcile. A
    /// refused or unreadable write is still judged, and still retries.
    fn verify_maximize_exit_layout(
        &mut self,
        report: &spool_domain::LayoutPassReport,
        display: &DisplayInfo,
    ) {
        let mut rejected = false;
        let expected = report
            .window_results
            .iter()
            .filter(|result| {
                let animated = result.transition.kind == spool_domain::TransitionKind::Animated;
                // A covered target's visible motion belongs to its cover: its
                // real window is written at the cover's timeline endpoint, so
                // this exit cannot see that frame yet (Item #167).
                if report
                    .standin_cover_flights
                    .iter()
                    .any(|flight| flight.window_id == result.window_id)
                {
                    return false;
                }
                match &result.status {
                    LayoutWindowStatus::Written(_) => !animated,
                    LayoutWindowStatus::Rejected { .. } => {
                        rejected = true;
                        true
                    }
                    LayoutWindowStatus::Skipped(_) => false,
                }
            })
            .map(|result| (result.window_id, result.transition.to))
            .filter(|(_, frame)| spool_domain::frame_is_visible(*frame, &[display.visible_frame]))
            .collect::<Vec<_>>();
        if rejected {
            // The exit plan did not land: the app refused a geometry the plan
            // needs, so the next settle must retry it instead of reporting a
            // clean exit with the target still maximized.
            self.retry_exit_layout();
            return;
        }
        if expected.is_empty() {
            return;
        }
        let Ok(windows) = self.desktop.window_rects(None) else {
            self.layout_deferred = true;
            self.retry_exit_layout();
            return;
        };
        for (window_id, frame) in expected {
            let actual = windows
                .iter()
                .find(|window| {
                    self.active_surface(window_id)
                        .is_some_and(|surface| window.id == surface)
                })
                .and_then(|window| window.cg_bounds);
            if !actual
                .is_some_and(|actual| spool_domain::rectangles_within_tolerance(frame, actual))
            {
                self.retry_exit_layout();
                return;
            }
        }
    }

    fn retry_exit_layout(&mut self) {
        self.scheduler
            .mark_dirty(spool_domain::DirtyReason::LayoutFactsUnreadable);
    }

    /// Global lifecycle exits apply to every Known Space that still holds
    /// transient Maximize state. Layout Memory is about to be dropped or
    /// paused as a whole, so leaving a background Space behind would strand
    /// its parked neighbours.
    ///
    /// The result names what this pass achieved per Space instead of a single
    /// aggregate flag: one Space's success must never imply another Space's
    /// pending exit is done (ADR-0032 constraint 3).
    pub(in crate::engine_host) fn exit_maximize_in_all_spaces(
        &mut self,
    ) -> BTreeMap<SpaceId, MaximizeExitAttempt> {
        self.exit_maximize_in_spaces(self.spaces.maximizing_spaces())
    }

    /// One lifecycle exit pass over exactly `spaces`. A `Deferred` Space still
    /// owes its exit; every other entry is resolved.
    pub(in crate::engine_host) fn exit_maximize_in_spaces(
        &mut self,
        spaces: impl IntoIterator<Item = SpaceId>,
    ) -> BTreeMap<SpaceId, MaximizeExitAttempt> {
        spaces
            .into_iter()
            .map(|space| (space, self.exit_maximize_in_space(space)))
            .collect()
    }

    /// Ends Maximize for one Known Space and restores its target and parked
    /// neighbours. The caller owns whether this Space is current: lifecycle
    /// exits may target a display that just disappeared.
    pub(in crate::engine_host) fn exit_maximize_in_space(
        &mut self,
        space: spool_domain::SpaceId,
    ) -> MaximizeExitAttempt {
        self.exit_maximize_in_space_with_focus(space, true)
    }

    /// [`Self::exit_maximize_in_space`] with the focus decision spelled out.
    ///
    /// `restore_focus` is false for the exits the focus itself caused (Monocle
    /// restoring the layout because the user selected a floating or unmanaged
    /// window): re-activating the old target there would take the focus back
    /// from the window the user just chose, and the next focus event would
    /// maximize it again.
    pub(in crate::engine_host) fn exit_maximize_in_space_with_focus(
        &mut self,
        space: spool_domain::SpaceId,
        restore_focus: bool,
    ) -> MaximizeExitAttempt {
        let (display, space_visible) = match self.desktop.displays() {
            Ok(displays) => {
                // One read answers both: where to restore the windows, and
                // whether this Space's resident Underlay panel may be
                // repopulated.
                // A background Space's handles stay retracted until a pass
                // that presents it does the work (ADR-0028).
                let space_visible = displays
                    .iter()
                    .any(|display| display.current_space == Some(space));
                let display = displays
                    .iter()
                    .find(|display| display.current_space == Some(space))
                    .or_else(|| displays.iter().find(|display| display.is_active))
                    .or_else(|| displays.first())
                    .cloned();
                (display, space_visible)
            }
            Err(error) => return MaximizeExitAttempt::Deferred(error.to_string()),
        };
        let Some(display) = display else {
            return MaximizeExitAttempt::Deferred("no display facts available".into());
        };
        let Some(exit) = self.spaces.stop_maximize_in_space(space) else {
            return MaximizeExitAttempt::NothingToExit;
        };

        // The target's cover is no longer wanted: the exit plan re-evaluates
        // every window it restores, including whether it needs a stand-in
        // again. Leaving a maximise is an object-level change (the cover's
        // reason is gone), so any pending settle is dropped rather than acted
        // on.
        self.pending_maximize_standin_settle.clear();
        // A cover flight in progress owed its endpoint to this Maximize entry;
        // the exit re-judges the window, so the deferred landing is dropped
        // with the timeline that would have fired it (Item #167).
        self.pending_maximize_cover_landings.clear();
        // Leaving a Maximize re-evaluates every window it restores, so any
        // frame timeline an earlier animated write started is superseded. The
        // exit pass registers its own below.
        self.cancel_frame_animations("maximize exit re-judges every window");

        let placements = self.maximize_exit_placements(space, &exit, &display);
        let pass_now = std::time::Instant::now();
        let report = {
            let registry_writer = registry_ports::RegistryWriter::new(&self.writer, &self.identity);
            let frame_writer = writers::FrameAnimatingWriter::new(&registry_writer);
            let writer = InteractiveWindowWriter(&frame_writer);
            let writer = standins::ControlGraceWriter::new(&writer, self.control_grace());
            self.spaces.apply_maximize_exit_placements(
                space,
                exit.target,
                &placements,
                display.visible_frame,
                &writer,
                &self.desktop_diagnostics,
                self.standins.as_mut(),
            )
        };
        let writes = report
            .window_results
            .iter()
            .filter(|result| matches!(result.status, LayoutWindowStatus::Written(_)))
            .filter_map(|result| {
                self.active_surface(result.window_id)
                    .map(|surface| (surface, result.transition))
            })
            .collect::<Vec<_>>();
        self.echo_ledger.arm_pass_writes(pass_now, &writes);
        // The restored windows carry the same animation intent their Maximize
        // entry did, so a tweening restore arms the bounded compositor-check
        // exemption (ADR-0044 §4) before the exit's own bounds readback and the
        // next reconcile judge the intermediate frames.
        if let Some(memory) = self.spaces.layout_memory_mut_for_space(Some(space)) {
            arm_animation_guards(&report, memory, pass_now);
        }
        // The exit's animated writes start frame timelines in the Space the
        // windows were restored into; the target's cover flight starts the
        // stand-in's timeline on the same clock (Item #167).
        self.register_frame_animations(&report, Some(space), false, &BTreeSet::new(), pass_now);
        self.start_maximize_cover_flights(&report, pass_now);
        // No wait for a new AX generation: the plan already resolved every
        // frame, and WindowServer bounds prove the visible ones landed.
        self.verify_maximize_exit_layout(&report, &display);

        self.retain_managed_standins();
        self.sync_standin_visibility_from_current_displays();
        // Give focus back to the window the user was maximizing. The AX focus
        // read depends on the snapshot the exit's own writes just invalidated,
        // so name the target directly instead of leaving the next Maximize
        // press to discover an empty Focus Owner.
        if restore_focus {
            let focus_target = self
                .spaces
                .contains_window_in_space(space, exit.target)
                .then_some(exit.target)
                .or_else(|| {
                    self.focused_window_id()
                        .and_then(|surface| self.logical_for_surface(surface))
                });
            if let Some(surface) = focus_target.and_then(|logical| self.active_surface(logical)) {
                self.activate_window(surface);
            }
        }
        if self.focus_owner().is_floating() {
            self.raise_floating_windows();
        }
        if space_visible {
            // Exit rebuilt the tiled layout, so the Split Handles come back
            // from the current Window Chain and Slot Profile rather than from
            // the geometry Maximize covered.
            self.present_split_handles_for_space(space, &display);
        }
        self.present_backdrop();
        MaximizeExitAttempt::Exited
    }

    /// Whether the Space is in transient Maximize. A maximizing Space presents
    /// no Tiled controls: its Split Handles and Slot Drag Handle describe
    /// container geometry the maximized window covers (ADR-0023, ADR-0029).
    /// The state is per Known Space, so other Spaces and displays keep their
    /// own presentation.
    pub(in crate::engine_host) fn space_is_maximizing(&self, space: spool_domain::SpaceId) -> bool {
        self.spaces.maximize_for_space(space).is_some()
    }
}
