use super::ActivationSpaceOrigin;
use super::EngineHost;
use super::NativePress;
use super::SplitHandleDragCover;
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, InteractionPresentationSpec, LayoutEffect,
    LayoutPassReport, OnScreenTransitionPolicy, PointerCursor, PointerEvent, Rect, SlotDragState,
    SlotDragTarget, SnapshotTarget, SpaceId, SplitHandlePlacement, StandInContent, WindowId,
    WindowLayer, WindowWriting, preview_interactive_layout, split_handle_at,
    split_handle_placements,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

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
        self.slot_handle_hover.pointer_moved(point, Instant::now());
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
            self.cover_split_handle_drag_windows(point, &placements, &displays);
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

    fn begin_slot_drag_at(
        &mut self,
        origin: spool_domain::PointerOrigin,
        point: spool_domain::Point,
    ) -> Option<SlotDragState> {
        let debug = crate::debug_seam::pointer_debug_enabled();
        if origin != spool_domain::PointerOrigin::Local {
            if debug {
                self.debug_pointer_stage("origin-not-local", origin, point, None);
            }
            return None;
        }
        let Some(space) = self.engine.current_space() else {
            if debug {
                self.debug_pointer_stage("no-current-space", origin, point, None);
            }
            return None;
        };
        let Some(display) = self.target_display() else {
            if debug {
                self.debug_pointer_stage("no-target-display", origin, point, Some(space));
            }
            return None;
        };
        let (tree, memory, focus_owner, profile, floating_ids) = {
            let Some(view) = self.engine.current_space_view() else {
                if debug {
                    self.debug_pointer_stage("no-space-view", origin, point, Some(space));
                }
                return None;
            };
            (
                view.spine_tree(),
                view.layout_memory().clone(),
                view.focus_owner(),
                view.slot_profile().clone(),
                view.floating_layer().order().to_vec(),
            )
        };
        let presentation = InteractionPresentationSpec::default();
        let Some(handle) = SlotDragState::handle_placement(
            space,
            &tree,
            focus_owner,
            display.visible_frame,
            presentation,
        ) else {
            if debug {
                self.debug_pointer_stage("no-handle-placement", origin, point, Some(space));
            }
            return None;
        };
        if !handle.handle_rect.contains(point) {
            if debug {
                self.debug_pointer_stage("outside-handle", origin, point, Some(space));
            }
            return None;
        }
        let Some(windows_front_to_back) =
            self.slot_drag_windows_front_to_back(&display, &floating_ids, &memory)
        else {
            if debug {
                self.debug_pointer_stage("inventory-unreadable", origin, point, Some(space));
            }
            return None;
        };
        if debug {
            self.debug_pointer_stage("armed", origin, point, Some(space));
        }
        SlotDragState::begin(
            point,
            spool_domain::SlotDragContext {
                space_id: space,
                tree: &tree,
                memory: &memory,
                focus_owner,
                profile: &profile,
                screen_bounds: display.visible_frame,
                presentation,
                windows_front_to_back: &windows_front_to_back,
            },
        )
    }

    fn slot_drag_windows_front_to_back(
        &mut self,
        display: &spool_domain::DisplayInfo,
        floating_ids: &[spool_domain::WindowId],
        memory: &spool_domain::LayoutMemory,
    ) -> Option<Vec<spool_domain::SlotDragWindowRect>> {
        // A mouse-down is not a reconcile pass, so no snapshot generation is
        // pinned for it. The window writes and Space events that precede a
        // press routinely invalidate the background AX snapshot, and a read in
        // that gap fails even though the next generation is already on its
        // way. Occlusion only needs WindowServer bounds, so the inventory is
        // read from the cheap bounds port instead of the AX snapshot. Adapters
        // that can only answer from an AX generation are still retried once
        // before the gesture is refused.
        let enumerated = match self.desktop.window_rects(Some(&display.id)) {
            Ok(windows) => windows,
            Err(_) => {
                self.desktop.ensure_window_snapshot();
                let retried = self.desktop.window_rects(Some(&display.id));
                self.desktop.commit_window_snapshot();
                match retried {
                    Ok(windows) => windows,
                    Err(error) => {
                        self.report_error(
                            "slot drag window inventory unreadable",
                            error.to_string(),
                        );
                        return None;
                    }
                }
            }
        };
        // The WindowServer bounds list is wider than the AX window list: it
        // also carries private window-server windows. The Space under the
        // pointer owns a backdrop at the display frame that is listed ahead of
        // every app window, and the Dock and menu bar own full-width windows
        // at their own levels. A drop resolves against app windows, so only
        // Normal-layer windows may mask a candidate Slot. This is the same
        // layer fallback the window filter already uses when a subrole is
        // unreadable, and it is what keeps a backdrop from masking every
        // target while the gesture still arms and paints its feedback.
        let mut windows = enumerated
            .into_iter()
            .filter(|window| window.layer == WindowLayer::Normal)
            .filter_map(|window| {
                Some(spool_domain::SlotDragWindowRect {
                    window_id: window.id,
                    rect: window.cg_bounds?,
                })
            })
            .collect::<Vec<_>>();
        // Managed floats are normally already in CG order. If enumeration
        // omitted one, retain its cached interaction rect and place it in front
        // of the tiled targets rather than silently allowing a drop through it.
        for window_id in floating_ids {
            if windows.iter().any(|window| window.window_id == *window_id) {
                continue;
            }
            if let Some(rect) = memory.interaction_rect(*window_id) {
                windows.insert(
                    0,
                    spool_domain::SlotDragWindowRect {
                        window_id: *window_id,
                        rect,
                    },
                );
            }
        }
        if crate::debug_seam::pointer_debug_enabled() {
            let mut fields = std::collections::BTreeMap::new();
            fields.insert("windows".into(), windows.len().to_string());
            self.diagnostics.report(DiagnosticEvent::new(
                spool_domain::DiagnosticLevel::Notice,
                "pointer slot drag inventory",
                fields,
                std::collections::BTreeMap::new(),
            ));
        }
        Some(windows)
    }

    fn update_pointer_drag(&mut self, point: spool_domain::Point) {
        if self.update_standin_control_drag(point) {
            self.refresh_pointer_cursor_at(point);
            return;
        }
        if self.slot_drag.is_some() {
            let valid = self
                .slot_drag
                .as_ref()
                .is_some_and(|slot_drag| self.slot_drag_is_current(slot_drag));
            if !valid {
                self.cancel_slot_drag();
            } else {
                let hover = self
                    .slot_drag
                    .as_ref()
                    .and_then(|slot_drag| slot_drag.window_at(point));
                if self.slot_drag_hover != hover {
                    self.slot_drag_hover = hover;
                    self.present_backdrop();
                }
            }
        } else if self.split_handle_drag.is_active() {
            let placements = self.current_split_handle_placements();
            let space = self.engine.current_space();
            let valid =
                space.is_some_and(|space| self.split_handle_drag.is_valid_for(space, &placements));
            if !valid {
                self.cancel_split_handle_drag();
            } else if let Some(change) = self.split_handle_drag.drag(point) {
                let min_size = self
                    .engine
                    .current_space_view()
                    .map(|view| view.spine_tree().config.min_container_size);
                if let Some(min_size) = min_size {
                    let changed = self.engine.adjust_ratio(
                        change.split_id,
                        change.left_child_index,
                        change.delta,
                        min_size,
                        change.parent_rect,
                    );
                    self.split_handle_profile_changed |= changed;
                }
                let placements = self.current_split_handle_placements();
                if let Some(space) = self.engine.current_space() {
                    self.interaction
                        .update_split_handles_for_space(space, &placements);
                }
                self.present_backdrop();
                self.follow_split_handle_drag_with_preview();
            }
        }
        self.refresh_pointer_cursor_at(point);
    }

    fn end_pointer_interaction(&mut self, point: spool_domain::Point) {
        if self.finish_standin_control_press(point) {
            return;
        }
        if let Some(slot_drag) = self.slot_drag.take() {
            let current = self.slot_drag_is_current(&slot_drag);
            let target = current.then(|| slot_drag.target_at(point)).flatten();
            if crate::debug_seam::pointer_debug_enabled() {
                let mut fields = std::collections::BTreeMap::new();
                fields.insert("current".into(), current.to_string());
                fields.insert("source".into(), slot_drag.source_window().0.to_string());
                fields.insert(
                    "target".into(),
                    format!("{:?}", target.as_ref().map(|target| target.window_id)),
                );
                fields.insert("point".into(), format!("{:.1},{:.1}", point.x, point.y));
                self.diagnostics.report(DiagnosticEvent::new(
                    spool_domain::DiagnosticLevel::Notice,
                    "pointer slot drag release",
                    fields,
                    std::collections::BTreeMap::new(),
                ));
            }
            self.slot_drag_hover = None;
            self.present_backdrop();
            self.set_drag_producer(super::DragGateProducer::SlotDrag, false);
            self.refresh_pointer_cursor_at(point);
            if let Some(SlotDragTarget { window_id, .. }) = target
                && self
                    .engine
                    .swap_windows(slot_drag.source_window(), window_id)
            {
                // Focus Owner stores the source WindowID, so the swap keeps
                // focus following the dragged content without activation.
                let _ = self.apply_interactive_layout();
            }
            return;
        }

        if self.split_handle_drag.is_active() {
            let placements = self.current_split_handle_placements();
            let valid = self
                .engine
                .current_space()
                .is_some_and(|space| self.split_handle_drag.is_valid_for(space, &placements));
            if !valid {
                self.cancel_split_handle_drag();
                self.refresh_pointer_cursor_at(point);
                return;
            }
            let profile_changed = self.split_handle_profile_changed;
            self.split_handle_profile_changed = false;
            self.split_handle_drag.end();
            self.present_backdrop();
            self.set_drag_producer(super::DragGateProducer::SplitHandle, false);
            self.refresh_pointer_cursor_at(point);
            // ADR-0021 order: the landing writes the real windows while the
            // drag covers are still up; only then are the covers withdrawn.
            let report = self.apply_interactive_layout();
            self.withdraw_split_handle_drag_standins_after_landing(report.as_ref());
            if profile_changed {
                self.persist_slot_profiles();
            }
        } else if self.native_press.is_some() {
            // Last branch by design: the begin guard makes a native press
            // mutually exclusive with slot/split gestures, so a MouseUp that
            // reaches here releases the press and lets the next open tick
            // converge the drag's end state in one settled pass.
            self.release_native_press("native drag press released", None);
            self.present_backdrop();
            self.refresh_pointer_cursor_at(point);
        }
    }

    fn refresh_pointer_cursor_at(&mut self, point: spool_domain::Point) {
        let cursor = if self.controls.pressed().is_some() {
            PointerCursor::Arrow
        } else if self.slot_drag.is_some() {
            PointerCursor::ClosedHand
        } else {
            self.split_handle_drag
                .cursor()
                .or_else(|| {
                    split_handle_at(point, &self.current_split_handle_placements())
                        .map(PointerCursor::for_handle)
                })
                .or_else(|| {
                    // ADR-0043 §5 (ticket 02): the handle's cursor follows the
                    // reveal verdict, not the raw placement rectangle. A
                    // hidden handle gives no directional cursor, so leaving
                    // the visible region restores the arrow instead of
                    // sticking to the open hand.
                    self.current_slot_drag_handle_placement()
                        .filter(|_| {
                            self.slot_handle_hover.presents()
                                && self.slot_handle_hover.contains(point)
                        })
                        .map(|_| PointerCursor::OpenHand)
                })
                .unwrap_or(PointerCursor::Arrow)
        };
        self.interaction.set_cursor(cursor);
    }

    pub(super) fn current_split_handle_placements(
        &self,
    ) -> Vec<spool_domain::SplitHandlePlacement> {
        let Some(display) = self.target_display() else {
            return Vec::new();
        };
        self.split_handle_placements_for(&display)
    }

    fn split_handle_placements_for(
        &self,
        display: &spool_domain::DisplayInfo,
    ) -> Vec<spool_domain::SplitHandlePlacement> {
        let Some(view) = self.engine.current_space_view() else {
            return Vec::new();
        };
        let tree = view.spine_tree();
        split_handle_placements(&tree, display.visible_frame)
    }

    pub(crate) fn current_slot_drag_handle_placement(
        &self,
    ) -> Option<spool_domain::SlotDragHandlePlacement> {
        let display = self.target_display()?;
        let space = self.engine.current_space()?;
        let view = self.engine.current_space_view()?;
        let tree = view.spine_tree();
        SlotDragState::handle_placement(
            space,
            &tree,
            view.focus_owner(),
            display.visible_frame,
            InteractionPresentationSpec::default(),
        )
    }

    pub(super) fn slot_drag_is_current(&self, slot_drag: &SlotDragState) -> bool {
        let Some(space) = self.engine.current_space() else {
            return false;
        };
        let Some(view) = self.engine.current_space_view() else {
            return false;
        };
        let tree = view.spine_tree();
        slot_drag.is_valid(space, &tree, view.slot_profile())
    }

    pub(super) fn cancel_slot_drag(&mut self) {
        let canceled_space = self.slot_drag.as_ref().map(SlotDragState::space_id);
        self.slot_drag = None;
        self.slot_drag_hover = None;
        // A Space switch hides the canceled Space's overlay before the next
        // presentation pass. Clear its surfaces now so a stale drag outline is
        // never revealed when the user returns.
        if let Some(space) = canceled_space {
            self.backdrop.present(Some(space), &[]);
        }
        self.present_backdrop();
        self.set_drag_producer(super::DragGateProducer::SlotDrag, false);
        self.interaction.set_cursor(PointerCursor::Arrow);
    }

    fn cancel_split_handle_drag(&mut self) {
        let profile_changed = self.split_handle_profile_changed;
        self.split_handle_profile_changed = false;
        self.split_handle_drag.end();
        self.withdraw_split_handle_drag_standins_after_cancel();
        self.present_backdrop();
        self.set_drag_producer(super::DragGateProducer::SplitHandle, false);
        self.interaction.set_cursor(PointerCursor::Arrow);
        if profile_changed {
            self.persist_slot_profiles();
        }
    }

    /// Covers the cascade windows of the Split the pointer grabbed (ADR-0040).
    ///
    /// The cascade set is every leaf under the dragged Split's node: a ratio
    /// change on that Split can only move frames inside its two subtrees, so
    /// covering them at MouseDown presents exactly the windows the gesture can
    /// affect. A window that already shows a stand-in keeps it — the cover is
    /// reused, never rebuilt — and its pre-drag rect is remembered so a cancel
    /// can restore it. Each cover the gesture creates is followed by one park
    /// write that moves the real window offscreen (ticket 07, ADR-0021's
    /// enter order: cover first, park second; ADR-0040 addendum), so the
    /// original window is hidden, not merely overlapped. Presentation and
    /// parking both go in before the drag gate opens.
    fn cover_split_handle_drag_windows(
        &mut self,
        point: spool_domain::Point,
        placements: &[SplitHandlePlacement],
        displays: &[spool_domain::DisplayInfo],
    ) {
        let Some(placement) = split_handle_at(point, placements) else {
            return;
        };
        let Some(display) = self.target_display_in(displays) else {
            return;
        };
        let (tree, memory) = {
            let Some(view) = self.engine.current_space_view() else {
                return;
            };
            (view.spine_tree(), view.layout_memory().clone())
        };
        let Some(split) = tree.find_node(placement.split_id) else {
            return;
        };
        let policy = OnScreenTransitionPolicy::new();
        let preview = preview_interactive_layout(&tree, display.visible_frame, &memory, &policy);
        let offscreen_corner = self.engine.offscreen_corner();
        let mut covered = BTreeMap::new();
        let mut taken_over = Vec::new();
        for (node_id, window_id) in split.all_leaves() {
            let Some(rect) = preview.layouts.get(&node_id).copied() else {
                continue;
            };
            // Ticket 07: a cascade window whose layout transition is still
            // running is handed to the follow clock here. Its timeline leaves
            // without landing, so this gesture's per-tick presents are the
            // only clock on the window (no double transition), and a canceled
            // gesture restores the pre-animation frame.
            let takeover = self.presentation.take_over_for_follow(window_id);
            if takeover.is_some() {
                taken_over.push(window_id);
            }
            let pre_rect = self.standins.stand_in_rect(window_id);
            if pre_rect.is_none() {
                // Cover first (ADR-0021). Content is the single ADR-0025 kind:
                // glass + badge until the refresh loop delivers the real
                // screenshot; presentation failure degrades to the same
                // fallback and never blocks the gesture.
                let aspect = if rect.size.height > 0.0 {
                    rect.size.width / rect.size.height
                } else {
                    1.0
                };
                self.standins
                    .present(window_id, rect, StandInContent::Snapshot(None));
                self.standins.register_snapshot(
                    window_id,
                    SnapshotTarget {
                        target_aspect_ratio: aspect,
                        best_capture_size: rect.size,
                    },
                );
                // Then park the real window offscreen (ticket 07): the cover
                // must hide the original window, not only overlap it, or the
                // real window shows the moment the cover leaves its rect.
                // The write rides the same primitive the proxy park uses; a
                // refusal keeps the cover up and is diagnosed below rather
                // than blocking the gesture.
                let park_rect = spool_domain::calculate_offscreen_rect(
                    rect.size,
                    display.visible_frame,
                    offscreen_corner,
                );
                if let Err(error) = self.writer.park(window_id, park_rect) {
                    let mut fields = BTreeMap::new();
                    fields.insert("window".into(), window_id.0.to_string());
                    fields.insert("reason".into(), error.to_string());
                    self.diagnostics.report(DiagnosticEvent::new(
                        spool_domain::DiagnosticLevel::Error,
                        "split handle drag park write refused",
                        fields,
                        BTreeMap::new(),
                    ));
                }
                covered.insert(
                    window_id,
                    SplitHandleDragCover {
                        pre_standin_rect: None,
                        parked_from: Some(rect),
                        takeover_origin: takeover.map(|takeover| takeover.origin),
                    },
                );
            } else {
                covered.insert(
                    window_id,
                    SplitHandleDragCover {
                        pre_standin_rect: pre_rect,
                        parked_from: None,
                        takeover_origin: takeover.map(|takeover| takeover.origin),
                    },
                );
            }
        }
        if covered.is_empty() {
            return;
        }
        if !taken_over.is_empty() {
            // The taken-over windows are no longer the transition layer's;
            // cascade-external timelines keep running (Q9) and keep their
            // ResizeRequest suppression. Announce the hand-over so the one
            // clock change is never silent.
            self.standins
                .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
            self.report_transition_diagnostic(
                "layout transitions handed over to the split handle drag",
                taken_over,
            );
        }
        // The covers' per-tick rect drift must not park the real windows
        // mid-gesture; the linkage resumes when the gesture ends (ADR-0040).
        let suppressed: BTreeSet<WindowId> = covered.keys().copied().collect();
        self.standins.set_resize_parking_suppressed(&suppressed);
        self.report_drag_standins_diagnostic(
            "split handle drag covers cascade windows",
            covered.keys().copied().collect(),
        );
        self.split_handle_drag_standins = covered;
    }

    /// Moves every covered stand-in to the preview traversal's rect (ADR-0040).
    ///
    /// One `present` per covered window per merged pointer tick, at exactly
    /// the rect an interactive landing would write for it (the same tree, the
    /// same cached constraints, the same three-state evaluation). The real
    /// windows stay untouched: zero writes, zero AX reads — ADR-0014 §4
    /// applies unchanged to the preview path.
    fn follow_split_handle_drag_with_preview(&mut self) {
        if self.split_handle_drag_standins.is_empty() {
            return;
        }
        let Some(display) = self.target_display() else {
            return;
        };
        let (tree, memory) = {
            let Some(view) = self.engine.current_space_view() else {
                return;
            };
            (view.spine_tree(), view.layout_memory().clone())
        };
        let policy = OnScreenTransitionPolicy::new();
        let preview = preview_interactive_layout(&tree, display.visible_frame, &memory, &policy);
        let covered = self
            .split_handle_drag_standins
            .keys()
            .copied()
            .collect::<BTreeSet<WindowId>>();
        for entry in &preview.entries {
            if !covered.contains(&entry.window_id) {
                continue;
            }
            let rect = match entry.effect {
                LayoutEffect::PlaceRealWindow(frame) => frame,
                LayoutEffect::SnapshotProxy { proxy_rect, .. } => proxy_rect,
                LayoutEffect::ParkedRealWindow { offscreen_rect } => offscreen_rect,
            };
            self.standins
                .present(entry.window_id, rect, StandInContent::Snapshot(None));
        }
    }

    /// Withdraws the covers the landing did not already consume. ADR-0021
    /// order: the landing writes the real frames while every cover is still
    /// up; only then do the covers leave.
    ///
    /// The landing itself dismisses each cover it successfully replaced
    /// (`apply_effect` writes, then dismisses). What can remain on screen
    /// afterwards: a window the landing skipped because the cached facts
    /// already place it at its target — its real window sits parked offscreen
    /// since MouseDown (ticket 07), so the cover only goes after one restore
    /// write puts it back on its pre-drag frame — a window that landed in the
    /// proxy state, and a window whose write was refused. A skipped window
    /// whose restore write is refused keeps its cover until the next
    /// reconcile converges; refusals are already diagnosed by the write path,
    /// and every remaining cover is announced once here (ticket 04), so a
    /// retained state is never silent (engineering rule 5).
    fn withdraw_split_handle_drag_standins_after_landing(
        &mut self,
        report: Option<&LayoutPassReport>,
    ) {
        let Some(report) = report else {
            // No landing ran, so no real window moved: the covers must not
            // outlive the gesture. Withdraw them the cancel way.
            self.withdraw_split_handle_drag_standins_after_cancel();
            return;
        };
        let covered: Vec<(WindowId, SplitHandleDragCover)> = self
            .split_handle_drag_standins
            .iter()
            .map(|(window_id, cover)| (*window_id, *cover))
            .collect();
        let covered_window_ids = covered
            .iter()
            .map(|(window_id, _)| *window_id)
            .collect::<Vec<_>>();
        let mut withdrawn = Vec::new();
        for (window_id, cover) in covered {
            if self.standins.stand_in_rect(window_id).is_none() {
                continue; // the landing already consumed this cover
            }
            let Some(result) = report
                .window_results
                .iter()
                .find(|result| result.window_id == window_id)
            else {
                continue; // the window left the tree mid-drag; reconcile converges
            };
            let skipped_at_target = matches!(
                result.status,
                spool_domain::LayoutWindowStatus::Skipped(
                    spool_domain::LayoutWindowReason::AlreadyAtTarget
                )
            );
            let parks_real_window = self
                .engine
                .current_space()
                .and_then(|space| self.engine.layout_memory_for_space(space))
                .is_some_and(|memory| memory.parks_real_window(window_id));
            if skipped_at_target && !parks_real_window {
                // Ticket 07: a cover taken over from a running transition has
                // no gesture park to restore — the transition parked the real
                // window — and the layout already holds the newest target, so
                // the landing converges on that target instead of the
                // pre-animation frame the cancel path restores. A target that
                // cannot be read falls back to the pre-animation frame.
                let restored = if cover.takeover_origin.is_some() {
                    let landing = self
                        .latest_layout_target(window_id)
                        .or(cover.takeover_origin);
                    match landing {
                        Some(frame) => self.restore_window_to(window_id, frame),
                        None => true,
                    }
                } else {
                    self.restore_parked_window(window_id, cover)
                };
                if !restored {
                    continue; // the restore write failed; the cover stays up
                }
                self.standins.dismiss(window_id);
                withdrawn.push(window_id);
            }
        }
        self.split_handle_drag_standins.clear();
        self.standins
            .set_resize_parking_suppressed(&BTreeSet::new());
        if !withdrawn.is_empty() {
            self.report_drag_standins_diagnostic(
                "split handle drag covers withdrawn after landing",
                withdrawn,
            );
        }
        // Engineering rule 5: a cover the landing left standing — its write
        // was refused, or the landing made no decision for its window — stays
        // the only surface over its container until reconcile converges
        // (ADR-0021, open question 3). Announce every retained cover so the
        // retained state is never silent, even when the write refusal itself
        // was already diagnosed by the layout pass.
        let presented = self
            .standins
            .presented_windows()
            .into_iter()
            .collect::<BTreeSet<_>>();
        let retained = covered_window_ids
            .into_iter()
            .filter(|window_id| presented.contains(window_id))
            .collect::<Vec<_>>();
        if !retained.is_empty() {
            self.report_drag_standins_diagnostic(
                "split handle drag covers retained until reconcile converges",
                retained,
            );
        }
    }

    /// The layout target the current tree holds for one window: where a
    /// landing that skips its write must converge (ticket 07). The memory
    /// projection is the same one the landing reads, so this never invents a
    /// frame the layout pass did not decide.
    fn latest_layout_target(&self, window_id: WindowId) -> Option<Rect> {
        let space = self.engine.window_space(window_id)?;
        self.engine
            .layout_memory_for_space(space)?
            .interaction_rect(window_id)
    }

    /// The frame an interactive landing would write for one window now, read
    /// from the same preview traversal the landing itself uses.
    ///
    /// The canceled gesture's takeover branch needs this rather than the
    /// remembered effect: a running transition has not recorded its target yet
    /// (memory keeps the pre-animation projection until the landing), so the
    /// memory answer is the frame ADR-0032 forbids restoring. The preview is
    /// pure tree geometry plus cached facts, so no live window is read. The
    /// window's own Space picks the display: a cancel caused by a Space leaving
    /// still reads the departed Space's geometry, not whatever Space is current
    /// now.
    fn latest_landing_target(&self, window_id: WindowId) -> Option<Rect> {
        let space = self.engine.window_space(window_id)?;
        let displays = self.desktop.displays().ok()?;
        let display = spool_domain::owner_display(&displays, space)?;
        let view = self.engine.view(space)?;
        let tree = view.spine_tree();
        let policy = OnScreenTransitionPolicy::new();
        preview_interactive_layout(&tree, display.visible_frame, view.layout_memory(), &policy)
            .entries
            .into_iter()
            .find(|entry| entry.window_id == window_id)
            .map(|entry| entry.effect.frame())
    }

    /// Whether the layout's remembered effect for `window_id` parks its real
    /// window (Snapshot Proxy or Maximize). A gesture must never write such a
    /// window on screen while the layout wants it parked (ADR-0040:63).
    fn window_parks_real_window(&self, window_id: WindowId) -> bool {
        self.engine
            .window_space(window_id)
            .and_then(|space| self.engine.layout_memory_for_space(space))
            .is_some_and(|memory| memory.parks_real_window(window_id))
    }

    /// Puts a drag-parked real window back on its pre-drag frame (ticket 07).
    ///
    /// One `place_interactive` write — the same instant on-screen leg the
    /// landing's restore uses — issued while the cover still rides above, so
    /// the window reappears without a bare-desktop frame (ADR-0021 restore
    /// order: write first, cover second). Returns whether the write was
    /// accepted; a refusal keeps the cover up and is diagnosed, never silent.
    fn restore_parked_window(&mut self, window_id: WindowId, cover: SplitHandleDragCover) -> bool {
        match cover.parked_from {
            Some(rect) => self.restore_window_to(window_id, rect),
            None => true, // the gesture never parked this window
        }
    }

    /// One restore write to an explicit frame, shared by the gesture's cancel
    /// path, its pre-drag restore, and the transition-takeover landing. A
    /// refusal keeps the cover up and is diagnosed.
    ///
    /// `place_interactive` locates the window through `AXWindows`, which lists
    /// only the Spaces the displays currently show (ticket 07 review, H1). A
    /// gesture canceled by a Space leaving therefore answers `WindowNotFound`
    /// for exactly the windows the cancel must put back. `AXWindows` *is* the
    /// visibility test here — a window it cannot name is by definition not on a
    /// visible Space — so a `WindowNotFound` retries through the bounded
    /// off-Space locator (the same instant leg the interrupted-transition
    /// landing and `restore.rs` use). Any other error is the write's own
    /// refusal and keeps the cover up.
    fn restore_window_to(&mut self, window_id: WindowId, rect: Rect) -> bool {
        let result = self
            .writer
            .place_interactive(window_id, rect)
            .or_else(|error| match error {
                spool_domain::WindowWriteError::WindowNotFound(_) => {
                    self.writer.place_off_space_instant(window_id, rect, false)
                }
                other => Err(other),
            });
        match result {
            Ok(()) => true,
            Err(error) => {
                let mut fields = BTreeMap::new();
                fields.insert("window".into(), window_id.0.to_string());
                fields.insert("reason".into(), error.to_string());
                self.diagnostics.report(DiagnosticEvent::new(
                    spool_domain::DiagnosticLevel::Error,
                    "split handle drag restore write refused",
                    fields,
                    BTreeMap::new(),
                ));
                false
            }
        }
    }

    /// Cancels the gesture's covers: covers this gesture created are
    /// withdrawn after one restore write puts the parked real window back on
    /// its pre-drag frame (ticket 07); reused pre-existing stand-ins go back
    /// to their pre-drag rect. A cover taken over from a running layout
    /// transition lands the window on the newest layout target instead — a
    /// canceled gesture is not a rollback (ADR-0032, ADR-0041 decision; the
    /// earlier revised ticket wording was the design round's mistake) — and
    /// only falls back to the pre-animation frame when no target can be read,
    /// exactly as the interrupted-transition landing does. A refused landing
    /// keeps the cover and the parked window for the next reconcile. The ratio
    /// preview is not rolled back (ADR-0022 semantics unchanged).
    fn withdraw_split_handle_drag_standins_after_cancel(&mut self) {
        if self.split_handle_drag_standins.is_empty() {
            return;
        }
        let covered = std::mem::take(&mut self.split_handle_drag_standins);
        let mut withdrawn = Vec::new();
        let mut landed_from_animation = Vec::new();
        let mut restored_from_animation = Vec::new();
        let mut retained_for_proxy = Vec::new();
        for (window_id, cover) in covered {
            if let Some(origin) = cover.takeover_origin {
                // A proxy-origin window's real frame is parked by the layout,
                // not by this gesture. Pulling it on screen would break
                // ADR-0040:63 the same way the landing's skip branch would, so
                // the cover stays as the proxy state's own presentation and
                // reconcile owns it from here.
                if self.window_parks_real_window(window_id) {
                    retained_for_proxy.push(window_id);
                    continue;
                }
                match self.latest_landing_target(window_id) {
                    Some(target) => {
                        if !self.restore_window_to(window_id, target) {
                            continue; // the landing write failed; the cover stays up
                        }
                        self.standins.dismiss(window_id);
                        landed_from_animation.push(window_id);
                    }
                    None => {
                        // No readable target: the pre-animation frame is the
                        // only fact left (ticket 09's documented fallback).
                        if !self.restore_window_to(window_id, origin) {
                            continue; // the restore write failed; the cover stays up
                        }
                        self.standins.dismiss(window_id);
                        restored_from_animation.push(window_id);
                    }
                }
                continue;
            }
            if !self.restore_parked_window(window_id, cover) {
                continue; // the restore write failed; the cover stays up
            }
            match cover.pre_standin_rect {
                Some(rect) => {
                    self.standins
                        .present(window_id, rect, StandInContent::Snapshot(None));
                }
                None => {
                    self.standins.dismiss(window_id);
                }
            }
            withdrawn.push(window_id);
        }
        self.standins
            .set_resize_parking_suppressed(&BTreeSet::new());
        if !withdrawn.is_empty() {
            self.report_drag_standins_diagnostic(
                "split handle drag covers withdrawn without writing",
                withdrawn,
            );
        }
        if !landed_from_animation.is_empty() {
            self.report_transition_diagnostic(
                "layout transitions landed their newest target after a canceled drag",
                landed_from_animation,
            );
        }
        if !restored_from_animation.is_empty() {
            self.report_transition_diagnostic(
                "layout transitions restored their pre-animation frame after a canceled drag",
                restored_from_animation,
            );
        }
        if !retained_for_proxy.is_empty() {
            self.report_drag_standins_diagnostic(
                "split handle drag covers retained for the layout's proxy state",
                retained_for_proxy,
            );
        }
    }

    /// One Notice per cover-lifecycle step, so a gesture's presentation
    /// decisions stay visible without a per-tick diagnostic flood.
    fn report_drag_standins_diagnostic(&self, message: &str, windows: Vec<WindowId>) {
        let mut fields = BTreeMap::new();
        fields.insert(
            "windows".into(),
            windows
                .iter()
                .map(|window_id| window_id.0.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
        self.diagnostics.report(DiagnosticEvent::new(
            spool_domain::DiagnosticLevel::Notice,
            message,
            fields,
            BTreeMap::new(),
        ));
    }

    pub(super) fn cancel_pointer_interactions_not_visible(
        &mut self,
        visible_spaces: &BTreeSet<SpaceId>,
    ) {
        // A native press on a window that left the visible Spaces is dead:
        // its MouseUp would land somewhere the user is not looking, and the
        // press half of the gate must not outlive the drag's Space. This
        // event path is the only live self-healing while the settled pass is
        // gated off.
        if self
            .native_press
            .as_ref()
            .is_some_and(|press| !visible_spaces.contains(&press.space))
        {
            self.release_native_press(
                "native drag press canceled",
                Some("press space no longer visible"),
            );
        }
        if self
            .split_handle_drag
            .space_id()
            .is_some_and(|space| !visible_spaces.contains(&space))
        {
            self.cancel_split_handle_drag();
        }
        if self
            .slot_drag
            .as_ref()
            .is_some_and(|drag| !visible_spaces.contains(&drag.space_id()))
        {
            self.cancel_slot_drag();
        }
    }

    /// Stops every pointer gesture without touching the resident handle
    /// windows. Space switches, application hiding and display changes call
    /// this: macOS owns handle visibility through Space collection affinity,
    /// and destroying the windows here would force a rebuild on return.
    pub(super) fn cancel_all_pointer_interactions(&mut self) {
        self.release_native_press(
            "native drag press canceled",
            Some("all pointer interactions canceled"),
        );
        self.hide_standin_controls();
        self.cancel_split_handle_drag();
        self.slot_drag = None;
        self.slot_drag_hover = None;
        self.set_drag_producer(super::DragGateProducer::SlotDrag, false);
        self.present_backdrop();
        self.interaction.set_cursor(PointerCursor::Arrow);
    }
}
