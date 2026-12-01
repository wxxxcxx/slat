//! Stand-in controls inside Snapshot Proxy stand-ins.
//!
//! The engine owns every decision here: which controls exist, when the cluster
//! is visible, which button a press landed on, and whether the action may be
//! dispatched. The platform only draws and animates. No pointer path reads AX:
//! capabilities are probed at engine-loop boundaries and cached per window.

use spool_domain::{
    StandInControl, StandInControlAction, StandInControlCapabilities, StandInControlMenuAction,
    StandInControlMenuItem, StandInControlMenuLayout, StandInControlsPresentationSpec, WindowId,
    WindowWriteError, WindowWriting,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// One control action may touch its window for this long before the next
/// reconcile may lay that window out again. Facts normally clear the grace much
/// earlier; the timeout is the "the app never answered" fallback. Native full
/// screen runs a longer animation and a Space transition, so it gets more room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) struct PressedControl {
    pub(super) window: WindowId,
    pub(super) control: StandInControl,
}

/// The engine-side confirmation of one control write and, when needed, its
/// bounded button fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) struct ControlFallback {
    /// Whether the attribute write was accepted. A refused write presses the
    /// button without waiting for a fact.
    pub(in crate::engine_host) write_accepted: bool,
    /// The first engine-loop tick at or after this instant may confirm and
    /// press.
    pub(in crate::engine_host) at: Instant,
    /// The button fallback already ran; it runs at most once.
    pub(in crate::engine_host) attempted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::engine_host) struct PendingControlAction {
    pub(super) action: StandInControlAction,
    pub(super) deadline: Instant,
    /// `None` for actions with no button fallback (close). Set right after the
    /// write so the fallback knows whether the write was accepted.
    pub(super) fallback: Option<ControlFallback>,
}

/// How many Accessibility capability reads one reconcile boundary may take.
/// Reads never run on the pointer path, so a re-presented stand-in depends on
/// this budget to become drawable again. The stand-in under the pointer is not
/// queued behind the budget: it takes its read at the engine-loop boundary
/// before the snapshot-gated reconcile (see
/// [`EngineHost::refresh_hovered_standin_control_capabilities`]).
pub(super) const MAX_CAPABILITY_READS_PER_RECONCILE: usize = 2;

/// The one open Control Menu. Its screen rect is the same rect the engine
/// hit-tests, so the platform can only draw it verbatim.
pub(in crate::engine_host) struct OpenControlMenu {
    pub(super) window: WindowId,
    pub(super) items: Vec<StandInControlMenuItem>,
    pub(super) layout: StandInControlMenuLayout,
    /// The row under the pointer. Rows are identified by their action, not
    /// their position, so a future second entry cannot confuse the two.
    pub(super) hovered: Option<StandInControlMenuAction>,
}

/// Everything the engine remembers about stand-in controls.
pub(in crate::engine_host) struct StandInControlsState {
    pub(super) spec: StandInControlsPresentationSpec,
    pub(super) hovered: Option<WindowId>,
    pub(super) hovered_control: Option<StandInControl>,
    pub(super) pressed: Option<PressedControl>,
    /// The last capability read per window. This is the drawable truth: an
    /// invalidation marks the entry stale instead of deleting it, so a
    /// re-presented stand-in can draw its real cluster while the confirming
    /// read is still pending.
    pub(super) capabilities: BTreeMap<WindowId, StandInControlCapabilities>,
    /// Windows whose entry above must be confirmed at the next reconcile
    /// boundary (a window fact arrived, or the Space/display inventory
    /// changed). The last known value stays drawable until that read lands.
    pub(super) stale_capabilities: BTreeSet<WindowId>,
    pub(super) pending: BTreeMap<WindowId, PendingControlAction>,
    pub(super) menu: Option<OpenControlMenu>,
    /// The green control the pointer has been resting on, and since when. The
    /// engine loop's boundary check turns this into an open menu; there is no
    /// extra timer.
    pub(super) menu_hover_since: Option<(WindowId, Instant)>,
    pub(super) menu_open_delay: Duration,
    pub(super) pressed_menu_item: Option<StandInControlMenuAction>,
    /// Capability reads that failed, so each window is diagnosed once rather
    /// than on every reconcile.
    pub(super) reported_read_failures: BTreeSet<WindowId>,
    /// Windows whose z-order inventory read failed, so the fail-open decision
    /// is diagnosed once per window rather than on every press.
    pub(super) reported_z_order_failures: BTreeSet<WindowId>,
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
            pending: BTreeMap::new(),
            menu: None,
            menu_hover_since: None,
            menu_open_delay: Duration::from_secs_f64(spec.menu_open_delay_seconds.max(0.0)),
            pressed_menu_item: None,
            reported_read_failures: BTreeSet::new(),
            reported_z_order_failures: BTreeSet::new(),
            reported_z_order_space_failures: BTreeSet::new(),
            reported_accessibility_denied: false,
            accessibility_denied: false,
        }
    }

    #[cfg(test)]
    pub(in crate::engine_host) fn set_menu_open_delay(&mut self, delay: Duration) {
        self.menu_open_delay = delay;
    }

    pub(in crate::engine_host) fn menu_is_open_for(&self, window: WindowId) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.window == window)
    }

    pub(in crate::engine_host) fn enabled(&self) -> bool {
        self.spec.enabled
    }

    pub(in crate::engine_host) fn pressed(&self) -> Option<PressedControl> {
        self.pressed
    }

    pub(in crate::engine_host) fn pending(&self) -> &BTreeMap<WindowId, PendingControlAction> {
        &self.pending
    }

    pub(in crate::engine_host) fn is_pending(&self, window: WindowId) -> bool {
        self.pending.contains_key(&window)
    }

    pub(in crate::engine_host) fn capabilities(
        &self,
        window: WindowId,
    ) -> Option<StandInControlCapabilities> {
        self.capabilities.get(&window).copied()
    }

    /// Whether at least one capability read has landed for this window. Until
    /// then the cluster has no honest state to draw.
    pub(super) fn knows_capabilities(&self, window: WindowId) -> bool {
        self.capabilities.contains_key(&window)
    }

    /// Keep the last known value drawable and have the next reconcile confirm
    /// it. Used where the window inventory moved but the windows themselves
    /// did not, so their Accessibility capabilities cannot have changed.
    pub(super) fn mark_capabilities_stale(&mut self, window: WindowId) {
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

/// The rows of one window's menu. A control that is absent from the window is
/// absent from the menu too; one that exists but is disabled keeps its row and
/// draws it greyed out, exactly like the button cluster.
pub(super) fn menu_items(capabilities: StandInControlCapabilities) -> Vec<StandInControlMenuItem> {
    StandInControlMenuAction::ALL
        .into_iter()
        .filter(|action| {
            let control = action.control();
            is_wired(control) && capabilities.availability(control).available
        })
        .map(|action| StandInControlMenuItem {
            action,
            title: action.title(),
            enabled: capabilities.availability(action.control()).is_actionable(),
        })
        .collect()
}

/// Whether a drawn row may be chosen right now. Capabilities are re-read at
/// reconcile boundaries, so an already-open menu can lose an action.
pub(super) fn menu_item_is_enabled(
    capabilities: Option<StandInControlCapabilities>,
    item: StandInControlMenuItem,
) -> bool {
    item.enabled
        && capabilities.is_some_and(|capabilities| {
            capabilities
                .availability(item.action.control())
                .is_actionable()
        })
}

/// Writer wrapper that drops layout writes for windows under a control action
/// grace period. Every other window keeps its normal settled/interactive path.
pub(in crate::engine_host) struct ControlGraceWriter<'a, W> {
    inner: &'a W,
    pending: &'a BTreeMap<WindowId, PendingControlAction>,
}

impl<'a, W> ControlGraceWriter<'a, W> {
    pub(in crate::engine_host) fn new(
        inner: &'a W,
        pending: &'a BTreeMap<WindowId, PendingControlAction>,
    ) -> Self {
        Self { inner, pending }
    }
}

impl<W: WindowWriting> WindowWriting for ControlGraceWriter<'_, W> {
    fn place(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
        clamping: bool,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place(window_id, frame, clamping)
    }

    fn place_animated(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place_animated(window_id, frame)
    }

    fn place_animated_for_pid(
        &self,
        pid: spool_domain::ProcessId,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place_animated_for_pid(pid, window_id, frame)
    }

    fn place_interactive(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place_interactive(window_id, frame)
    }

    fn place_interactive_animated(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.place_interactive_animated(window_id, frame)
    }

    fn park(&self, window_id: WindowId, frame: spool_domain::Rect) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.park(window_id, frame)
    }

    fn park_interactive(
        &self,
        window_id: WindowId,
        frame: spool_domain::Rect,
    ) -> Result<(), WindowWriteError> {
        if self.pending.contains_key(&window_id) {
            return Ok(());
        }
        self.inner.park_interactive(window_id, frame)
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

    fn press_fullscreen_button(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.press_fullscreen_button(window_id)
    }

    fn close(&self, window_id: WindowId) -> Result<(), WindowWriteError> {
        self.inner.close(window_id)
    }
}
#[cfg(test)]
mod tests {
    use super::{ControlGraceWriter, PendingControlAction};
    use spool_domain::{Rect, StandInControlAction, WindowId, WindowWriteError, WindowWriting};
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
        fn place(
            &self,
            window_id: WindowId,
            _frame: Rect,
            _clamping: bool,
        ) -> Result<(), WindowWriteError> {
            self.places.borrow_mut().push(window_id);
            Ok(())
        }
        fn place_animated(
            &self,
            window_id: WindowId,
            _frame: Rect,
        ) -> Result<(), WindowWriteError> {
            self.animated_places.borrow_mut().push(window_id);
            Ok(())
        }
        fn place_interactive_animated(
            &self,
            window_id: WindowId,
            _frame: Rect,
        ) -> Result<(), WindowWriteError> {
            self.animated_places.borrow_mut().push(window_id);
            Ok(())
        }
        fn park(&self, window_id: WindowId, _frame: Rect) -> Result<(), WindowWriteError> {
            self.parks.borrow_mut().push(window_id);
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
        let pending = std::collections::BTreeMap::from([(
            WindowId(1),
            PendingControlAction {
                action: StandInControlAction::Close,
                deadline: Instant::now() + Duration::from_secs(1),
                fallback: None,
            },
        )]);
        let grace = ControlGraceWriter::new(&writer, &pending);

        grace
            .place(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0), true)
            .unwrap();
        grace
            .place_interactive(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .park(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .park_interactive(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .place_animated(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .place_interactive_animated(WindowId(1), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        assert!(writer.places.borrow().is_empty());
        assert!(writer.animated_places.borrow().is_empty());
        assert!(writer.parks.borrow().is_empty());

        grace
            .place(WindowId(2), Rect::new(0.0, 0.0, 10.0, 10.0), true)
            .unwrap();
        grace
            .park(WindowId(2), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        grace
            .place_animated(WindowId(2), Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap();
        assert_eq!(writer.places.borrow().as_slice(), &[WindowId(2)]);
        assert_eq!(writer.animated_places.borrow().as_slice(), &[WindowId(2)]);
        assert_eq!(writer.parks.borrow().as_slice(), &[WindowId(2)]);

        // Non-layout operations still reach the real writer, so the press and
        // any activation are never swallowed by the grace period.
        grace.close(WindowId(1)).unwrap();
        assert_eq!(writer.closes.borrow().as_slice(), &[WindowId(1)]);
    }
}
