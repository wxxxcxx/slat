use super::*;

/// Diagnosed when AX focus lands on a window whose Known Space no display is
/// currently showing. Reported once per `(focused_space, current_space)` pair.
pub(super) const INVISIBLE_AX_FOCUS_MESSAGE: &str = "AX focus in an invisible Space ignored";

/// Diagnosed once per daemon when the platform reports that Accessibility
/// cannot answer `AXMinSize` / `AXMaxSize` at all (macOS 27). `WindowLimits`
/// then comes only from the WindowServer's own constraint query.
pub(super) const WINDOW_LIMITS_UNAVAILABLE_MESSAGE: &str =
    "AX window size limits unavailable; WindowServer constraints are the only source";

/// Diagnosed once per episode when a system focus fact cannot be read.
pub(super) const FOCUS_UNREADABLE_MESSAGE: &str = "focused window unreadable";

/// Diagnosed once per refusal episode when a command that needs a Focus Owner
/// could not resolve one from the live system read. The command does nothing.
pub(super) const COMMAND_FOCUS_REFUSED_MESSAGE: &str = "focus command refused";

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(super) fn report_observation_failure(&self, failure: &WindowObservationFailure) {
        let mut fields = BTreeMap::new();
        fields.insert("pid".into(), failure.pid.0.to_string());
        fields.insert("reason".into(), failure.reason.clone());
        // ADR-0032: an unreadable AX fact is not an absent window. The window
        // stays a fact through the Session Window Set poll; name that fallback
        // so the degradation is visible in the log instead of only in behavior.
        fields.insert("fallback".into(), "sessionWindowSetPoll".into());
        // A just-launched application often answers `AXErrorCannotComplete`
        // while it is still starting up. The next activation event (and every
        // reconcile for a managed application) retries registration, so the
        // polling fallback usually lasts milliseconds, not until discovery.
        fields.insert(
            "retry".into(),
            "nextApplicationEventOrManagedReconcile".into(),
        );
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            "window observation could not be established",
            fields,
            BTreeMap::new(),
        ));
    }

    pub(super) fn report_window_error(&self, message: &str, window_id: WindowId, reason: String) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window_id.0.to_string());
        fields.insert("reason".into(), reason);
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    pub(super) fn report_state_transition(&self, message: &str, key: &str, value: String) {
        let mut fields = BTreeMap::new();
        fields.insert(key.into(), value);
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    /// A Layout Geometry Echo was absorbed (ADR-0014 §4), so this fact never
    /// became a Dirty Mark. Reported at `Info` rather than `Notice`: layout
    /// passes routinely produce these, so they are diagnostic detail, but the
    /// file sink keeps everything above `Debug`, which leaves the line
    /// available when a write the application did not honor has to be traced
    /// back. At most one line per window per suppression round; `fact` names
    /// the first absorbed kind, `suppression_remaining_ms` the round's leftover
    /// budget, `write_generation` the write whose echo this was, and `evidence`
    /// how the frame was checked (`matched`, `expectation-missing`, or
    /// `unreadable`).
    pub(super) fn report_layout_echo_absorbed(
        &self,
        window: WindowId,
        generation: u64,
        fact: &'static str,
        evidence: &'static str,
        remaining: Duration,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window.0.to_string());
        fields.insert("fact".into(), fact.into());
        fields.insert("write_generation".into(), generation.to_string());
        fields.insert("evidence".into(), evidence.into());
        fields.insert(
            "suppression_remaining_ms".into(),
            remaining.as_millis().to_string(),
        );
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Info,
            "layout geometry echo absorbed",
            fields,
            BTreeMap::new(),
        ));
    }

    /// A geometry fact arrived inside a suppression round but the WindowServer
    /// reports a frame the write did not ask for, so the fact is treated as a
    /// real change: the echo entry is dropped and the scheduler marks dirty.
    /// Reported at `Notice` with both frames and the write generation, which is
    /// how this line is told apart from an absorbed echo at `Info`.
    pub(super) fn report_layout_echo_mismatch(
        &self,
        window: WindowId,
        generation: u64,
        fact: &'static str,
        expected: Rect,
        observed: Rect,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), window.0.to_string());
        fields.insert("fact".into(), fact.into());
        fields.insert("write_generation".into(), generation.to_string());
        fields.insert("expected_frame".into(), describe_rect(expected));
        fields.insert("observed_frame".into(), describe_rect(observed));
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "layout geometry echo did not match the write",
            fields,
            BTreeMap::new(),
        ));
    }

    /// One line per Focus Owner change, so adoption latency is visible in the
    /// log: `source` says whether the `ApplicationActivated` live read, the
    /// retained background fact, or the full reconcile adopted the window.
    pub(super) fn report_focus_adopted(&self, source: &str, window: WindowId) {
        let mut fields = BTreeMap::new();
        fields.insert("source".into(), source.into());
        fields.insert("window".into(), window.0.to_string());
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "focus owner adopted",
            fields,
            BTreeMap::new(),
        ));
    }

    /// Reports AX focus landing in an invisible Space, at most once per
    /// `(focused_space, current_space)` pair so a stuck AX focus does not log
    /// on every tick.
    pub(super) fn report_invisible_ax_focus(&mut self, focused_space: SpaceId) {
        let current_space = self.spaces.current_space();
        let pair = (focused_space, current_space);
        if self.focus_guard.last_reported_invisible_focus == Some(pair) {
            return;
        }
        self.focus_guard.last_reported_invisible_focus = Some(pair);
        let mut fields = BTreeMap::new();
        fields.insert("focused_space".into(), focused_space.0.to_string());
        fields.insert(
            "current_space".into(),
            current_space
                .map(|space| space.0.to_string())
                .unwrap_or_else(|| "none".into()),
        );
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            INVISIBLE_AX_FOCUS_MESSAGE,
            fields,
            BTreeMap::new(),
        ));
    }

    /// A ratio shortcut with no applicable split is a deliberate no-op, not a
    /// failure; it must still be diagnosable when a hotkey appears dead.
    pub(super) fn report_layout_ratio_no_op(
        &self,
        action: LayoutRatioAction,
        outcome: SlotProfileEditOutcome,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("action".into(), action.as_str().into());
        fields.insert("reason".into(), outcome.as_str().into());
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "layout ratio shortcut has no target",
            fields,
            BTreeMap::new(),
        ));
    }

    /// A requested Space switch did not settle through the system gesture.
    ///
    /// There is deliberately no private fallback: `SLSManagedDisplaySetCurrentSpace`
    /// skips the WindowServer's shown-Space bookkeeping and can leave two
    /// Spaces composited on one display, so the command reports failure and
    /// leaves the next attempt to the user or the next automatic pass.
    pub(super) fn report_space_switch_failure(
        &self,
        space: SpaceId,
        display: &DisplayId,
        outcome: SpaceSwitchOutcome,
    ) {
        let mut fields = BTreeMap::new();
        fields.insert("space".into(), space.0.to_string());
        fields.insert("display".into(), display.0.clone());
        fields.insert("outcome".into(), outcome.as_str().into());
        fields.insert(
            "reason".into(),
            "the native Space gesture did not land; no private current-Space write was attempted"
                .into(),
        );
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            "Space switch failed",
            fields,
            BTreeMap::new(),
        ));
    }

    /// A `SpaceTarget::Index` named an ordinal the display does not have.
    ///
    /// The shortfall is reported instead of clamped: an index past the strip is
    /// a configuration mistake, and switching to the nearest Space would hide
    /// it behind a switch that looks like it worked.
    pub(super) fn report_space_index_out_of_range(&self, display: &DisplayInfo, index: usize) {
        let available = display.spaces.as_ref().map_or(0, Vec::len);
        let mut fields = BTreeMap::new();
        fields.insert("display".into(), display.id.0.clone());
        fields.insert("requestedIndex".into(), index.to_string());
        fields.insert("availableSpaces".into(), available.to_string());
        fields.insert(
            "reason".into(),
            format!("display has only {available} Spaces; requested index {index}"),
        );
        self.desktop_diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            "Space index out of range",
            fields,
            BTreeMap::new(),
        ));
    }

    pub(super) fn report_error(&self, message: &str, reason: String) {
        let mut fields = BTreeMap::new();
        fields.insert("reason".into(), reason);
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Error,
            message,
            fields,
            BTreeMap::new(),
        ));
    }
}
