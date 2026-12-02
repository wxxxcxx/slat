use super::ActivationSpaceOrigin;
use super::DragGateProducer;
use super::EngineDesktop;
use super::EngineHost;
use super::NativePress;
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, InteractionPresentationSpec, LayoutPassReport,
    PointerCursor, PointerEvent, SlotDragState, SlotDragTarget, SpaceId, WindowLayer,
    WindowWriting, split_handle_at, split_handle_placements,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

mod drag;

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Feeds one pointer position into the Slot Drag Handle's reveal machine
    /// (ADR-0043 §5).
    ///
    /// Membership is judged against the current visible difference, so a
    /// pointer over a covered pixel is simply outside. While a Slot Drag or
    /// Split Handle gesture owns the pointer the machine is frozen: the
    /// reveal neither enters nor exits on motion, and the gesture's cancel
    /// paths own the reset. The machine's verdict is consumed by the draw
    /// migration (ticket 02); this ticket only keeps it driven and its state
    /// deterministic.
    fn update_slot_handle_hover(&mut self, point: spool_domain::Point) {
        if self.slot_drag.is_some() || self.split_handle_drag.is_active() {
            return;
        }
        self.slot_handle_presenter
            .pointer_moved(point, Instant::now());
    }

    pub(crate) fn on_pointer_event(&mut self, event: PointerEvent) {
        if crate::debug_seam::pointer_debug_enabled() {
            let mut fields = std::collections::BTreeMap::new();
            let (kind, origin, point) = match &event {
                PointerEvent::MouseDown { origin, point, .. } => ("down", *origin, *point),
                PointerEvent::MouseDragged { origin, point } => ("drag", *origin, *point),
                PointerEvent::MouseMoved { origin, point } => ("move", *origin, *point),
                PointerEvent::MouseUp { origin, point, .. } => ("up", *origin, *point),
            };
            fields.insert("kind".into(), kind.into());
            fields.insert("origin".into(), format!("{origin:?}"));
            fields.insert("point".into(), format!("{:.1},{:.1}", point.x, point.y));
            fields.insert(
                "gate".into(),
                format!(
                    "desktop_io={} tiling={} slot_drag={} split_active={}",
                    self.desktop_io_enabled,
                    self.engine.effective_tiling_enabled(),
                    self.slot_drag.is_some(),
                    self.split_handle_drag.is_active()
                ),
            );
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "pointer engine event",
                fields,
                std::collections::BTreeMap::new(),
            ));
        }
        if !self.desktop_io_enabled || !self.engine.effective_tiling_enabled() {
            return;
        }
        self.report_probe_pointer_event(&event);
        match event {
            PointerEvent::MouseDown { origin, point, .. } => {
                self.update_slot_handle_hover(point);
                self.begin_pointer_interaction(origin, point);
            }
            PointerEvent::MouseMoved { point, .. } => {
                self.update_slot_handle_hover(point);
                self.update_standin_control_hover(point);
                self.refresh_pointer_cursor_at(point);
            }
            PointerEvent::MouseDragged { point, .. } => self.update_pointer_drag(point),
            PointerEvent::MouseUp { point, .. } => self.end_pointer_interaction(point),
        }
    }

    fn report_probe_pointer_event(&self, event: &PointerEvent) {
        #[cfg(debug_assertions)]
        if crate::debug_seam::system_probe_window_ids().is_some() {
            let point = match event {
                PointerEvent::MouseDown { point, .. }
                | PointerEvent::MouseDragged { point, .. }
                | PointerEvent::MouseMoved { point, .. }
                | PointerEvent::MouseUp { point, .. } => Some(*point),
            };
            let placements = self.current_split_handle_placements();
            let hit = point
                .and_then(|point| split_handle_at(point, &placements))
                .is_some();
            let slot_handle = self.current_slot_drag_handle_placement();
            let slot_handle_hit = point
                .zip(slot_handle.as_ref())
                .is_some_and(|(point, placement)| placement.handle_rect.contains(point));
            let mut fields = std::collections::BTreeMap::new();
            fields.insert(
                "event".into(),
                match event {
                    PointerEvent::MouseDown { .. } => "down",
                    PointerEvent::MouseDragged { .. } => "drag",
                    PointerEvent::MouseMoved { .. } => "move",
                    PointerEvent::MouseUp { .. } => "up",
                }
                .into(),
            );
            fields.insert(
                "point".into(),
                point
                    .map(|point| format!("{:.1},{:.1}", point.x, point.y))
                    .unwrap_or_else(|| "unreadable".into()),
            );
            fields.insert("placements".into(), placements.len().to_string());
            fields.insert(
                "handle_rects".into(),
                placements
                    .iter()
                    .map(|placement| {
                        let rect = placement.handle_rect;
                        format!(
                            "{:.1},{:.1},{:.1},{:.1}",
                            rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("|"),
            );
            fields.insert("hit".into(), hit.to_string());
            fields.insert("slot_handle_hit".into(), slot_handle_hit.to_string());
            fields.insert(
                "slot_handle_rect".into(),
                slot_handle
                    .map(|placement| {
                        let rect = placement.handle_rect;
                        format!(
                            "{:.1},{:.1},{:.1},{:.1}",
                            rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
                        )
                    })
                    .unwrap_or_default(),
            );
            fields.insert(
                "slot_drag_active".into(),
                self.slot_drag.is_some().to_string(),
            );
            fields.insert(
                "active".into(),
                self.split_handle_drag.is_active().to_string(),
            );
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "probe pointer event",
                fields,
                std::collections::BTreeMap::new(),
            ));
        }
    }

    fn begin_pointer_interaction(
        &mut self,
        origin: spool_domain::PointerOrigin,
        point: spool_domain::Point,
    ) {
        // Split Handles, the focused Slot's Slot Drag Handle and a native
        // press on a managed window are the pointer interactions owned by
        // chain layout. Ordinary content drags remain application/macOS
        // input, but the settled pass they used to trigger is gated by the
        // native press below.
        if self.split_handle_drag.is_active()
            || self.slot_drag.is_some()
            || self.native_press.is_some()
        {
            return;
        }
        let slot_drag = self.begin_slot_drag_at(origin, point);
        if let Some(slot_drag) = slot_drag {
            self.slot_drag = Some(slot_drag);
            self.slot_drag_hover = None;
            self.set_drag_producer(super::DragGateProducer::SlotDrag, true);
            self.present_backdrop();
            self.refresh_pointer_cursor_at(point);
            return;
        }
        // One inventory read serves both the Split Handle hit test and the
        // stand-in Space check below. An unreadable inventory leaves the
        // pointer display unknown, which is the same position as a pointer
        // that is on no display: the active Space decides.
        let displays = match self.desktop.displays() {
            Ok(displays) => displays,
            Err(error) => {
                self.report_error("display inventory unreadable", error.to_string());
                Vec::new()
            }
        };
        let placements = self
            .target_display_in(&displays)
            .map(|display| self.split_handle_placements_for(&display))
            .unwrap_or_default();
        // The Underlay panel sits below normal windows, so only a click that
        // actually reached a Spool window (Local) is a handle click. A click
        // on a handle pixel covered by a window is delivered to that window
        // and must not start a Split Handle drag (ADR-0038).
        if origin == spool_domain::PointerOrigin::Local
            && self
                .engine
                .current_space()
                .is_some_and(|space| self.split_handle_drag.begin(space, point, &placements))
        {
            self.split_handle_profile_changed = false;
            self.set_drag_producer(super::DragGateProducer::SplitHandle, true);
            self.present_backdrop();
            self.refresh_pointer_cursor_at(point);
            return;
        }
        // Hover reveal is driven by pointer motion only. A click on a hidden
        // cluster must fall through to the ordinary stand-in focus behaviour
        // instead of both revealing and pressing a button in one event.
        if self.begin_standin_control_press(point) {
            return;
        }
        if let Some(window_id) = self.standins.stand_in_at(point) {
            // A click operates on what is already visible, so a stand-in is
            // only an interaction source while it really belongs to the Space
            // under the pointer. Crossing a Space here would yank the user to
            // another Space through the activation itself.
            if !self.stand_in_is_in_pointer_space(window_id, point, &displays) {
                return;
            }
            self.focus_window_in_current_space(window_id);
            self.activate_in_visible_space(window_id, ActivationSpaceOrigin::Pointer);
            self.present_backdrop();
            return;
        }
        // A press that reached a managed real window starts a native drag the
        // application owns. The engine must not write frames while the user
        // holds the window: every AX moved fact would otherwise run a settled
        // pass that pulls the window back mid-drag. The press half of the
        // drag gate closes here and reopens on MouseUp, a cancel-path event,
        // or an explicit manual reconcile — never on a timeout.
        self.begin_native_press_hit_test(point, &displays);
    }

    /// Recognizes a native drag press on a managed real window at `point`.
    ///
    /// The hit test reads the WindowServer's front-to-back order, so the
    /// window that actually received the press decides — not the layout's
    /// guess. The press belongs to the first window on screen that contains
    /// the point; it arms the gate only when that window is one of the
    /// engine's tree/floating members and is not Spool's own (stand-ins and
    /// overlays share this process and their presses carry no real-window
    /// move facts; a stand-in hit returned before this runs). An unreadable
    /// inventory or an unmanaged press target leaves the gate open — the
    /// behavior then degrades to the pre-fix status quo, never to a stuck
    /// gate.
    fn begin_native_press_hit_test(
        &mut self,
        point: spool_domain::Point,
        displays: &[spool_domain::DisplayInfo],
    ) {
        let windows = match self.desktop.window_hit_test_order() {
            Ok(windows) => windows,
            Err(error) => {
                self.report_error("window hit-test order unreadable", error.to_string());
                return;
            }
        };
        let own_pid = spool_domain::ProcessId(std::process::id() as i32);
        // The window the press landed on is the first on-screen window whose
        // bounds contain the point; earlier entries without the point (or
        // without readable bounds, which the WindowServer treats as not
        // hit-testable here) do not receive it. A window in front of a
        // managed one that contains the point owns the press, so the managed
        // window below it must not gate anything.
        let Some(hit) = windows
            .iter()
            .filter(|window| window.is_on_screen)
            .find(|window| {
                window.pid != own_pid
                    && window
                        .cg_bounds
                        .is_some_and(|bounds| bounds.contains(point))
            })
        else {
            return;
        };
        // A stand-in covering the real window receives the press itself; its
        // handling above already returned, so reaching this point means the
        // press landed on the real window. Keep the explicit check anyway:
        // stand-in rects and CG bounds can disagree while a transition runs.
        if self.standins.stand_in_at(point).is_some() {
            return;
        }
        if !self.engine.managed_window_ids().contains(&hit.id) {
            return;
        }
        let Some(space) = self
            .visible_space_under_pointer(point, displays)
            .or_else(|| self.engine.current_space())
        else {
            return;
        };
        self.native_press = Some(NativePress {
            window_id: hit.id,
            space,
            started_at: std::time::Instant::now(),
        });
        self.native_press_reported_overdue = false;
        self.set_drag_producer(super::DragGateProducer::NativePress, true);
    }

    /// Releases the native press: the shared release path behind MouseUp,
    /// the cancel paths and the manual reconcile's force release. The dirty
    /// marks accumulated while the gate was closed converge on the next open
    /// tick.
    fn release_native_press(&mut self, message: &str, reason: Option<&str>) {
        let press = self.native_press.take();
        self.native_press_reported_overdue = false;
        self.set_drag_producer(super::DragGateProducer::NativePress, false);
        let Some(press) = press else {
            return;
        };
        let mut fields = BTreeMap::new();
        fields.insert("window".into(), press.window_id.0.to_string());
        if let Some(reason) = reason {
            fields.insert("reason".into(), reason.to_string());
        }
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    /// Whether a stand-in hit is inside the Visible Space under the pointer.
    ///
    /// The pointer's Space is the one its display currently shows; when the
    /// pointer sits on no display, or that display reports no Space, the
    /// system active Space stands in. An unreadable Space, or unreadable
    /// membership, fails closed: the click is not a Spool interaction.
    ///
    /// A *decidable* refusal -- the membership was read and does not contain
    /// the pointer's Space -- is expected during ordinary use and goes to the
    /// bounded per-window, per-Space aggregation as a `Notice`. Only the
    /// unreadable cases, where the guard cannot decide at all, stay `Error`.
    pub(super) fn stand_in_is_in_pointer_space(
        &mut self,
        window_id: spool_domain::WindowId,
        point: spool_domain::Point,
        displays: &[spool_domain::DisplayInfo],
    ) -> bool {
        let Some(space) = self.visible_space_under_pointer(point, displays) else {
            self.report_activation_space_refusal(
                window_id,
                "pointer Space is unreadable: no display Space and no active Space".into(),
            );
            return false;
        };
        match self.desktop.spaces_of_window(window_id) {
            Ok(Some(spaces)) if spaces.contains(&space) => true,
            Ok(Some(spaces)) => {
                self.note_pointer_space_refusal(
                    window_id,
                    space,
                    format!(
                        "stand-in is not in the pointer's Space #{}: live {spaces:?}",
                        space.0
                    ),
                );
                false
            }
            Ok(None) => {
                self.report_activation_space_refusal(
                    window_id,
                    "live Space membership is unavailable".into(),
                );
                false
            }
            Err(error) => {
                self.report_activation_space_refusal(window_id, error.to_string());
                false
            }
        }
    }

    /// Hover-only variant of the Space check: no diagnosis, because merely
    /// moving the pointer over a stand-in is not an activation attempt.
    pub(super) fn stand_in_is_in_pointer_space_quiet(
        &self,
        window_id: spool_domain::WindowId,
        point: spool_domain::Point,
    ) -> bool {
        let Ok(displays) = self.desktop.displays() else {
            return false;
        };
        let Some(space) = self.visible_space_under_pointer(point, &displays) else {
            return false;
        };
        matches!(
            self.desktop.spaces_of_window(window_id),
            Ok(Some(spaces)) if spaces.contains(&space)
        )
    }

    pub(super) fn visible_space_under_pointer(
        &self,
        point: spool_domain::Point,
        displays: &[spool_domain::DisplayInfo],
    ) -> Option<SpaceId> {
        displays
            .iter()
            .find(|display| display.frame.contains(point))
            .and_then(|display| display.current_space)
            .or_else(|| self.desktop.active_space().ok().flatten())
    }

    fn debug_pointer_stage(
        &self,
        stage: &str,
        origin: spool_domain::PointerOrigin,
        point: spool_domain::Point,
        space: Option<SpaceId>,
    ) {
        let mut fields = std::collections::BTreeMap::new();
        fields.insert("stage".into(), stage.into());
        fields.insert("origin".into(), format!("{origin:?}"));
        fields.insert("point".into(), format!("{:.1},{:.1}", point.x, point.y));
        if let Some(space) = space {
            fields.insert("space".into(), space.0.to_string());
        }
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            "pointer slot drag stage",
            fields,
            std::collections::BTreeMap::new(),
        ));
    }
}
