//! Stand-in controls inside Snapshot Proxy stand-ins.
//!
//! The engine owns every decision here: which controls exist, when the cluster
//! is visible, which button a press landed on, and whether the action may be
//! dispatched. The platform only draws and animates. No pointer path reads AX:
//! capabilities are probed at engine-loop boundaries and cached per window.

use spool_domain::{
    DisplayId, LogicalWindowId, SpaceId, StandInControl, StandInControlCapabilities,
    StandInControlsPresentationSpec, WindowId, WindowWriteError, WindowWriting, WriteIntent,
    WriteKind,
};
use std::collections::{BTreeMap, BTreeSet};

use super::control_grace::ControlGrace;

/// One control action may touch its window for this long before the next
/// reconcile may lay that window out again. Facts normally clear the grace much
/// earlier; the timeout is the "the app never answered" fallback. Native full
/// screen runs a longer animation and a Space transition, so it gets more room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) struct PressedControl {
    pub(super) window: LogicalWindowId,
    pub(super) control: StandInControl,
}

/// How many Accessibility capability reads one reconcile boundary may take.
/// Reads never run on the pointer path, so a re-presented stand-in depends on
/// this budget to become drawable again. The stand-in under the pointer is not
/// queued behind the budget: it takes its read at the engine-loop boundary
/// before the snapshot-gated reconcile (see
/// [`EngineHost::refresh_hovered_standin_control_capabilities`]).
pub(super) const MAX_CAPABILITY_READS_PER_RECONCILE: usize = 2;

/// Everything the engine remembers about stand-in controls.
pub(in crate::engine_host) struct StandInControlsState {
    pub(super) spec: StandInControlsPresentationSpec,
    pub(super) hovered: Option<LogicalWindowId>,
    pub(super) hovered_control: Option<StandInControl>,
    pub(super) pressed: Option<PressedControl>,
    /// The last capability read per window. This is the drawable truth: an
    /// invalidation marks the entry stale instead of deleting it, so a
    /// re-presented stand-in can draw its real cluster while the confirming
    /// read is still pending.
    pub(super) capabilities: BTreeMap<LogicalWindowId, StandInControlCapabilities>,
    /// Windows whose entry above must be confirmed at the next reconcile
    /// boundary (a window fact arrived, or the Space/display inventory
    /// changed). The last known value stays drawable until that read lands.
    pub(super) stale_capabilities: BTreeSet<LogicalWindowId>,
    /// The Control Action Grace fact: which window may still be touched by
    /// its control action. Shared by handle with the stand-in host and the
    /// writers; this state is the sole owner.
    pub(super) pending: ControlGrace,
    /// Capability reads that failed, so each window is diagnosed once rather
    /// than on every reconcile.
    pub(super) reported_read_failures: BTreeSet<LogicalWindowId>,
    /// Windows whose z-order inventory read failed, so the fail-open decision
    /// is diagnosed once per window rather than on every press.
    pub(super) reported_z_order_failures: BTreeSet<LogicalWindowId>,
    /// Windows whose Space membership made the z-order guard fail open -- a
    /// candidate occluder's membership, or the pointer's Visible Space itself.
    /// Keyed by platform window number so each decision is diagnosed once
    /// rather than on every press.
    pub(super) reported_z_order_space_failures: BTreeSet<WindowId>,
    pub(super) reported_accessibility_denied: bool,
    /// Accessibility is refused, so no capability can be read and no control
    /// may be drawn.
    pub(super) accessibility_denied: bool,
}

impl StandInControlsState {
    pub(in crate::engine_host) fn new(spec: StandInControlsPresentationSpec) -> Self {
        Self {
            spec,
            hovered: None,
            hovered_control: None,
            pressed: None,
            capabilities: BTreeMap::new(),
            stale_capabilities: BTreeSet::new(),
            pending: ControlGrace::empty(),
            reported_read_failures: BTreeSet::new(),
            reported_z_order_failures: BTreeSet::new(),
            reported_z_order_space_failures: BTreeSet::new(),
            reported_accessibility_denied: false,
            accessibility_denied: false,
        }
    }

    pub(in crate::engine_host) fn enabled(&self) -> bool {
        self.spec.enabled
    }

    pub(in crate::engine_host) fn pressed(&self) -> Option<PressedControl> {
        self.pressed
    }

    pub(in crate::engine_host) fn is_pending(&self, window: LogicalWindowId) -> bool {
        self.pending.contains(window)
    }

    /// The live handle to the Control Action Grace fact, for the one
    /// construction-time bind to the stand-in host.
    pub(in crate::engine_host) fn control_grace(&self) -> ControlGrace {
        self.pending.clone()
    }

    pub(in crate::engine_host) fn capabilities(
        &self,
        window: LogicalWindowId,
    ) -> Option<StandInControlCapabilities> {
        self.capabilities.get(&window).copied()
    }

    /// Whether at least one capability read has landed for this window. Until
    /// then the cluster has no honest state to draw.
    pub(super) fn knows_capabilities(&self, window: LogicalWindowId) -> bool {
        self.capabilities.contains_key(&window)
    }

    /// Keep the last known value drawable and have the next reconcile confirm
    /// it. Used where the window inventory moved but the windows themselves
    /// did not, so their Accessibility capabilities cannot have changed.
    pub(super) fn mark_capabilities_stale(&mut self, window: LogicalWindowId) {
        if self.capabilities.contains_key(&window) {
            self.stale_capabilities.insert(window);
        }
    }
}

pub(super) fn is_wired(control: StandInControl) -> bool {
    // Zoom is deliberately absent: only the three actions that take the window
    // out of layout are real affordances under Spool.
    matches!(
        control,
        StandInControl::Close | StandInControl::Minimize | StandInControl::Fullscreen
    )
}

/// Writer wrapper that drops layout writes for windows under a control action
/// grace period. Every other window keeps its normal settled/interactive path.
pub(in crate::engine_host) struct ControlGraceWriter<W> {
    inner: W,
    pending: ControlGrace,
}

impl<W> ControlGraceWriter<W> {
    pub(in crate::engine_host) fn new(inner: W, pending: ControlGrace) -> Self {
        Self { inner, pending }
    }
}

impl<W: WindowWriting> WindowWriting for ControlGraceWriter<W> {
    /// Layout writes for a window under a control action grace period are
    /// dropped silently — the action itself decides that window's next frame,
    /// so a placement racing the action would fight it. Every other intent is
    /// a passthrough: control writes (raise, activate, minimize, button
    /// presses, close) always reach the inner writer.
    fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        if matches!(
            intent.kind,
            WriteKind::Park { .. } | WriteKind::Unpark { .. } | WriteKind::Place { .. }
        ) && self
            .pending
            .contains(LogicalWindowId(u64::from(window_id.0)))
        {
            return Ok(());
        }
        self.inner.write(window_id, intent)
    }

    fn raise(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.raise(window_id)
    }

    fn activate(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.activate(window_id)
    }

    fn minimize(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.minimize(window_id)
    }

    fn press_minimize_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_minimize_button(window_id)
    }

    fn enter_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.enter_fullscreen(window_id)
    }

    fn exit_fullscreen(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.exit_fullscreen(window_id)
    }

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_fullscreen_button(window_id)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.close(window_id)
    }

    fn terminate_application(&self, pid: i32) -> Result<(), WindowWriteError> {
        self.inner.terminate_application(pid)
    }

    fn create_space_on_display(&self, display_id: &DisplayId) -> spool_domain::CreateSpaceOutcome {
        self.inner.create_space_on_display(display_id)
    }

    fn destroy_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        space_index: usize,
    ) -> spool_domain::DestroySpaceOutcome {
        self.inner
            .destroy_space_on_display(display_id, space_id, space_index)
    }

    fn move_space_on_display(
        &self,
        display_id: &DisplayId,
        space_id: SpaceId,
        target_index: usize,
    ) -> spool_domain::MoveSpaceOutcome {
        self.inner
            .move_space_on_display(display_id, space_id, target_index)
    }
}
#[cfg(test)]
mod tests {
    use super::super::control_grace::{ControlGrace, PendingControlAction};
    use super::ControlGraceWriter;
    use spool_domain::{
        LogicalWindowId, Rect, StandInControlAction, TransitionKind, WindowId, WindowWriteError,
        WindowWriting, WriteAxes, WriteIntent, WriteKind,
    };
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct RecordingWriter {
        places: RefCell<Vec<WindowId>>,
        animated_places: RefCell<Vec<WindowId>>,
        parks: RefCell<Vec<WindowId>>,
        closes: RefCell<Vec<WindowId>>,
    }

    impl WindowWriting for RecordingWriter {
        fn write(&self, window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
            match intent.kind {
                WriteKind::Park { .. } | WriteKind::Unpark { .. } => {
                    self.parks.borrow_mut().push(window_id)
                }
                WriteKind::Place { .. } => {
                    let _ = TransitionKind::Instant;
                    self.places.borrow_mut().push(window_id)
                }
            }
            Ok(())
        }
        fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
            Ok(())
        }
        fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
            self.closes.borrow_mut().push(window_id);
            Ok(())
        }
    }

    #[test]
    pub(super) fn the_grace_wrapper_drops_layout_writes_for_its_window_only() {
        let writer = RecordingWriter::default();
        let pending = ControlGrace::empty();
        pending.insert(
            LogicalWindowId(1),
            PendingControlAction {
                action: StandInControlAction::Close,
                deadline: Instant::now() + Duration::from_secs(1),
                fallback: None,
            },
        );
        let grace = ControlGraceWriter::new(&writer, pending);
        let frame = Rect::new(0.0, 0.0, 10.0, 10.0);
        let place = |clamping| WriteIntent {
            frame,
            kind: WriteKind::Place {
                transition: TransitionKind::Instant,
                reach: spool_domain::Reach::Visible,
                clamping,
                pid: None,
                interactive: false,
                axes: WriteAxes::Full,
            },
        };
        let place_animated = WriteIntent {
            frame,
            kind: WriteKind::Place {
                transition: TransitionKind::Instant,
                reach: spool_domain::Reach::Visible,
                clamping: false,
                pid: None,
                interactive: false,
                axes: WriteAxes::Full,
            },
        };

        grace.write(WindowId(1), place(true)).unwrap();
        grace.write(WindowId(1), place(false)).unwrap();
        grace.write(WindowId(1), WriteIntent::park(frame)).unwrap();
        grace.write(WindowId(1), place_animated).unwrap();
        assert!(writer.places.borrow().is_empty());
        assert!(writer.animated_places.borrow().is_empty());
        assert!(writer.parks.borrow().is_empty());

        grace.write(WindowId(2), place(true)).unwrap();
        grace.write(WindowId(2), WriteIntent::park(frame)).unwrap();
        grace.write(WindowId(2), place_animated).unwrap();
        assert_eq!(writer.places.borrow().len(), 2);
        assert_eq!(writer.animated_places.borrow().len(), 0);
        assert_eq!(writer.parks.borrow().as_slice(), &[WindowId(2)]);

        // Non-layout operations still reach the real writer, so the press and
        // any activation are never swallowed by the grace period.
        grace.close(WindowId(1)).unwrap();
        assert_eq!(writer.closes.borrow().as_slice(), &[WindowId(1)]);
    }
}
