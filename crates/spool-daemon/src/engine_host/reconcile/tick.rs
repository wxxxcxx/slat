use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_tick(&mut self) {
        let now = std::time::Instant::now();
        self.echo_ledger.retain_expired(now);
        // AppKit completion callbacks land on the main run loop between
        // engine iterations; their mailbox is drained on the same boundary
        // (ADR-0014): landings serialize by completion order, and no tick
        // work exists for them anymore (ticket 04 retired the per-tick
        // presentation; ADR-0044 §2/§3).
        self.drain_transition_completions();
        // The reveal machine rides the same boundary: its debounce deadlines
        // are loop-boundary work, and the recompute triggers the window-stack
        // events marked are consumed here (ADR-0043 §2/§5).
        self.advance_slot_handle_hover(now);
        // The Split Divider's exit deadline and occluder recompute ride the
        // same boundary (`.scratch/split-divider/spec.md`).
        self.advance_split_divider_hover(now);
        self.confirm_appeared_writes(now);
        self.poll_session_window_set_if_due();
        // A Maximize layout pass keeps the target's stand-in for one frame.
        // Settle it here from live facts, before the reconcile gate: waiting
        // for another Maximize pass would leave the cover above the real window
        // for as long as the AX snapshot stays invalidated, while hiding it
        // unconditionally would expose a hole when the window cannot be shown.
        self.settle_pending_maximize_standins();
        // Confirmation and the bounded button fallback for a dispatched control
        // action ride the engine loop, never the pointer path. Run before the
        // grace expiry so a due fallback is pressed while its action still owns
        // the window.
        self.confirm_pending_control_actions();
        self.expire_standin_control_actions();
        // The menu dwell rides this boundary instead of adding a timer. It
        // reads displays only, never Accessibility, so it is safe off the
        // pointer path.
        self.update_standin_control_menu();
        self.standins.drain_events();
        if !self.facts.effective_tiling_enabled() {
            self.appeared_write_confirmations.clear();
            // Tiling is off: the layout writes that owed size legs no longer
            // own the windows (Item #145 ticket 2).
            self.cancel_staged_animated("tiling disabled");
            return;
        }
        // The staged size legs of animated both-axes writes advance on this
        // boundary (Item #145 ticket 2). They wait only on a cheap
        // WindowServer read, never on the AX snapshot generation the
        // reconcile below is gated on.
        self.advance_pending_animated_size_stages(now);
        // A tween exemption that outlived its deadline asks this tick for one
        // settle check (Item #145 ticket 3, ADR-0044 Amendment 6): the mark
        // below runs the settled pass, which judges the WindowServer frame and
        // rewrites only the axes that missed. Marking after the scan and
        // before `take_for_tick` is what makes the check land in this tick.
        self.expire_tween_exemptions(now);
        // A window the WindowServer no longer lists is evicted from the tree
        // here, before the gate below: the accessibility inventory that would
        // otherwise report the removal can stay invalidated for arbitrarily
        // long, and no reconcile pass is needed to know a window is gone
        // (Item #137 ticket 137b).
        self.poll_window_liveness_if_due(now);
        // A hover reveal waits only on its window's capability read, never on
        // the AX snapshot generation the reconcile pass is gated on. Take that
        // read here, before the gate, so pointing at a stand-in reveals its
        // cluster in this engine-loop iteration.
        self.refresh_hovered_standin_control_capabilities();
        self.report_overdue_native_press(now);
        if let Some(mark) = self.scheduler.take_for_tick() {
            self.finish_maximize_lifecycle_exits();
            // A display change's parked rescue runs after those exits: the
            // exit rebuilds each maximizing Space from its chain, which is how
            // most parked windows come back on screen. What is left parked
            // afterwards is what the new display set has to be judged against.
            self.finish_parked_rescue();
            if !self.desktop.prepare_window_snapshot() {
                self.adopt_focus_from_background_fact();
                self.scheduler.requeue_for_tick(mark);
                self.note_snapshot_gate_deferral();
                return;
            }
            self.snapshot_gate_deferrals = 0;
            self.report_state_transition(
                "engine loop reconcile",
                "reasons",
                mark.reasons()
                    .map(|reason| format!("{reason:?}"))
                    .collect::<Vec<_>>()
                    .join(","),
            );
            // Count the pass only after it ran, and only when it actually read
            // the facts it needed. A pass that could not read the display
            // inventory or a Space's membership did not reconcile anything
            // (ADR-0032 constraint 3).
            // The pass origin is the dirty mark's own mapping (item #131,
            // ADR-0042): a display topology change reflows its surviving
            // displays, a Manual Reconcile animates its corrections, and a
            // tile removal (window closed/minimized/hidden, App hidden or
            // terminated) animates the survivors into the freed space. Every
            // other reason — window moves/resizes above all — keeps the
            // instant semantics of the spec's entry matrix, so an event storm
            // never produces animation noise.
            let origin = mark.pass_origin();
            let outcome = self.sync_windows(origin);
            self.desktop.commit_window_snapshot();
            // A Space switch landing replay: focus usually follows the Space
            // without a new system focus event, so the ring judgement is
            // applied once more to the live focus fact (ticket 03).
            self.replay_focus_ring_after_space_change();
            // The pass above is the moment the engine adopted the new Space
            // (`adopt_space_if_needed` / the post-traversal restore), so the
            // Space-switch Toast describes a state that really changed
            // (`.scratch/toast/spec.md`).
            self.present_space_toast_after_space_change();
            if outcome.is_complete() {
                self.completed_reconciles += 1;
            }
        }
    }

    /// How often a run of gate deferrals repeats its line: the first miss and
    /// every this many after it. A generation that keeps being invalidated
    /// leaves a bounded trace instead of either silence or a line per tick.
    const SNAPSHOT_GATE_DEFERRAL_REPORT_EVERY: u32 = 60;

    /// Count one reconcile pass that deferred at the snapshot gate and report
    /// the first deferral plus every [`Self::SNAPSHOT_GATE_DEFERRAL_REPORT_EVERY`]th.
    fn note_snapshot_gate_deferral(&mut self) {
        self.snapshot_gate_deferrals = self.snapshot_gate_deferrals.saturating_add(1);
        let deferrals = self.snapshot_gate_deferrals;
        if deferrals == 1 || deferrals.is_multiple_of(Self::SNAPSHOT_GATE_DEFERRAL_REPORT_EVERY) {
            self.report_state_transition(
                "engine loop reconcile",
                "gate",
                format!("snapshot unprepared ({deferrals})"),
            );
        }
    }

    /// Adopt the system focus at `ApplicationActivated` time.
    ///
    /// This is the same adoption policy as the reconcile path applied to a
    /// directly-read fact. It is skipped while a gesture owns the screen or
    /// while layout is off, because the deferred reconcile adopts focus when
    /// those conditions clear.
    pub(super) fn adopt_focus_from_live_system_fact(&mut self) {
        if !self.desktop_io_enabled || !self.facts.effective_tiling_enabled() {
            return;
        }
        if !self.scheduler.gates_open() {
            return;
        }
        match self.desktop.focused_window_now() {
            Ok(Some(focused)) => self.adopt_focus_fact(focused, "applicationActivated"),
            Ok(None) => self.present_backdrop(),
            // An unreadable live read keeps the previous Focus Owner; the
            // reconcile the event still schedules retries the read.
            Err(_) => {}
        }
    }

    pub(super) fn adopt_focus_from_background_fact(&mut self) {
        let Some(focused) = self.desktop.recent_focused_window() else {
            return;
        };
        self.adopt_focus_fact(focused, "backgroundFact");
    }

    pub(super) fn adopt_focus_fact(
        &mut self,
        focused: spool_domain::LiveWindow,
        source: &'static str,
    ) {
        if self.spaces.is_maximizing()
            && self
                .spaces
                .maximize_target()
                .is_some_and(|target| target != focused.id())
        {
            self.present_backdrop();
            return;
        }
        if let Some((suppressed_window, suppressed_pointer)) =
            self.focus_guard.suppressed_system_focus
            && suppressed_window == focused.id()
            && self
                .desktop
                .pointer_location()
                .is_ok_and(|pointer| pointer == suppressed_pointer)
        {
            // The activation was refused and the pointer has not moved, so the
            // stale system focus must not win back the Focus Owner.
            self.present_backdrop();
            return;
        }
        self.focus_guard.suppressed_system_focus = None;
        let floating_focused = self
            .spaces
            .current_view()
            .is_some_and(|view| view.floating_layer().contains(focused.id()));
        if floating_focused {
            self.spaces.focus_floating_window(focused.id());
            self.raise_floating_windows();
            self.present_backdrop();
            return;
        }
        if self.spaces.focus_owner() == spool_domain::FocusOwner::Tiling(focused.id()) {
            self.present_backdrop();
            return;
        }
        let Some(space) = self.spaces.window_space(focused.id()) else {
            return;
        };
        if !self
            .spaces
            .current_view()
            .is_some_and(|view| view.window_chain().contains(focused.id()))
            && !self
                .spaces
                .view(space)
                .is_some_and(|view| view.window_chain().contains(focused.id()))
        {
            return;
        }
        // A background focus fact may name a window in a Space the user is not
        // looking at: macOS keeps a per-Space focus memory. Adopting it would
        // point the current tree and the handles at an
        // invisible Space, and the next `present` would bind that Space's
        // windows to the visible one. `check_and_update_focus` guards the same
        // way; this path runs while the snapshot gate is closed and must not
        // bypass it.
        match self.space_is_visible(space) {
            Some(true) => {}
            Some(false) => {
                self.report_invisible_ax_focus(space);
                return;
            }
            // An unreadable display inventory is not evidence of visibility:
            // never switch Spaces on doubt.
            None => return,
        }
        if let Ok(displays) = self.desktop.displays()
            && let Some(display) = displays.iter().find(|display| {
                display
                    .current_space
                    .is_some_and(|focused_space| focused_space == space)
            })
        {
            self.focus_guard.focus_display_id = Some(display.id.clone());
        }
        if self.spaces.current_space() != Some(space) {
            self.spaces.ensure_space(space);
            self.spaces.switch_space(space);
        }
        self.report_focus_adopted(source, focused.id());
        self.spaces.set_focused_window(Some(focused.id()));
        self.present_backdrop();
    }
}
