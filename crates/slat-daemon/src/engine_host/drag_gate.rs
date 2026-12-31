use super::*;

/// The settled-reconcile gate's producers, one half each.
///
/// `ReconcileScheduler::set_gate` is a boolean switch, but three independent
/// gestures can close the same `ReconcileGate::Dragging` half: a native press
/// on a managed window, a Slot Drag and a Split Handle drag. A second
/// MouseDown while one gesture is live used to arm the second producer, and
/// the first MouseUp would then reopen the gate underneath the still-live
/// gesture. This registry hands each producer its own half; the scheduler's
/// gate only opens when every producer has released its half, mirroring the
/// `SharedDragGate` the pre-2026-11-22 drag.rs carried.
#[derive(Debug, Default)]
pub(super) struct DragGateProducers {
    pub(super) native_press: bool,
    pub(super) slot_drag: bool,
    pub(super) split_handle: bool,
}

impl DragGateProducers {
    const fn any_active(&self) -> bool {
        self.native_press || self.slot_drag || self.split_handle
    }
}

/// One drag-gate producer half. Each live gesture owns exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragGateProducer {
    NativePress,
    SlotDrag,
    SplitHandle,
}

/// A native (application-owned) window drag the engine recognized at
/// MouseDown. The press half of the drag gate stays closed while it lives;
/// it is released by MouseUp, by a cancel-path event, or by an explicit
/// manual reconcile. There is deliberately no timeout that reopens it:
/// an automatic reopen mid-drag would bring the pull-back defect back,
/// only stochastically.
#[derive(Debug, Clone, Copy)]
pub(super) struct NativePress {
    pub(super) window_id: WindowId,
    pub(super) space: SpaceId,
    pub(super) started_at: Instant,
}

impl<D, W, G, S> EngineHost<D, W, G, S>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
    S: crate::standin_host::StandInHostPort,
{
    /// Test-only direct gate access. Production closes and opens the drag
    /// gate exclusively through [`Self::set_drag_producer`] (and the
    /// debug-only e2e seam), so the producer counts stay the one source of
    /// truth; the Settling gate has no producer registry.
    #[cfg(test)]
    pub(crate) fn set_gate(&mut self, gate: ReconcileGate, open: bool) {
        self.scheduler.set_gate(gate, open);
    }

    /// Sets whether `producer` holds the drag gate closed.
    ///
    /// The scheduler gate closes when the first producer goes live and only
    /// reopens once every producer has released its half, so a second gesture
    /// arming underneath a live one can never be reopened by the first
    /// gesture's MouseUp. The e2e debug seam's half counts the same way.
    pub(super) fn set_drag_producer(&mut self, producer: DragGateProducer, live: bool) {
        match producer {
            DragGateProducer::NativePress => self.drag_gate_producers.native_press = live,
            DragGateProducer::SlotDrag => self.drag_gate_producers.slot_drag = live,
            DragGateProducer::SplitHandle => self.drag_gate_producers.split_handle = live,
        }
        self.sync_drag_gate();
    }

    /// Applies the producer registry to the scheduler gate: closed while any
    /// producer holds a half, open once every half is released.
    fn sync_drag_gate(&mut self) {
        // The e2e seam's half exists only in debug builds, so the release
        // build reads the producer registry alone.
        #[cfg(debug_assertions)]
        let any_active = self.drag_gate_producers.any_active() || self.e2e_drag_gate_debug_producer;
        #[cfg(not(debug_assertions))]
        let any_active = self.drag_gate_producers.any_active();
        self.scheduler
            .set_gate(ReconcileGate::Dragging, !any_active);
    }

    /// The e2e debug seam's way to close the drag gate without a gesture.
    /// It rides the same producer registry a gesture would, so a later
    /// `force_release_drag_gate` (the same RPC's user-request path) releases
    /// it through the same counts — the debug gate cannot leak past the
    /// producer bookkeeping.
    #[cfg(debug_assertions)]
    pub(crate) fn close_drag_gate_for_e2e(&mut self) {
        self.e2e_drag_gate_debug_producer = true;
        self.scheduler.set_gate(ReconcileGate::Dragging, false);
    }

    /// Reopens the drag gate for an explicit user request (manual reconcile
    /// RPC). Clears the native press — the user's convergence request outranks
    /// a drag the application owns (ADR-0032) — and reports the release.
    ///
    /// Live Slot Drag / Split Handle gestures keep their halves: those are
    /// Slat-owned interactions whose contracts ("exactly one interactive
    /// layout at the commit") a queued reconcile must not break open.
    ///
    /// Returns whether a closed gate was actually forced open, so the caller
    /// can report the outcome.
    pub(crate) fn force_release_drag_gate(&mut self) -> bool {
        let was_closed = !self.scheduler.gates_open();
        let had_press = self.native_press.is_some();
        self.native_press = None;
        self.native_press_reported_overdue = false;
        self.drag_gate_producers.native_press = false;
        #[cfg(debug_assertions)]
        {
            self.e2e_drag_gate_debug_producer = false;
        }
        self.sync_drag_gate();
        if was_closed {
            let mut fields = BTreeMap::new();
            fields.insert("trigger".to_string(), "manual reconcile".to_string());
            fields.insert("native press cleared".to_string(), had_press.to_string());
            self.diagnostics.report(DiagnosticEvent::new(
                slat_platform_api::legacy::DiagnosticLevel::Notice,
                "drag gate force-released by user request",
                fields,
                BTreeMap::new(),
            ));
        }
        was_closed
    }

    pub(super) fn persist_slot_profiles(&self) {
        if let Err(error) = self.profile_store.save(&self.spaces.slot_profiles()) {
            let mut fields = BTreeMap::new();
            fields.insert("reason".into(), error.to_string());
            self.diagnostics.report(DiagnosticEvent::new(
                slat_platform_api::legacy::DiagnosticLevel::Error,
                "slot profile store write failed",
                fields,
                BTreeMap::new(),
            ));
        }
    }
}
