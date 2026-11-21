use super::EngineHost;
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, DragGesture, DragSource, DragSwapPlacement,
    InteractionPresentationSpec, PointerCursor, PointerEvent, ReconcileGate, SharedDragGate, Size,
    WindowId, WindowWriting, drag_target_at, split_handle_at, split_handle_placements,
    tiled_window_in_layer_order,
};

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_pointer_event(&mut self, event: PointerEvent) {
        if !self.desktop_io_enabled || !self.engine.tiling_enabled() {
            return;
        }
        self.report_probe_pointer_event(&event);
        match event {
            PointerEvent::MouseDown { point, .. } => {
                self.finish_pending_drag_as_miss();
                self.begin_pointer_interaction(point);
            }
            PointerEvent::MouseMoved { point, .. } => self.refresh_pointer_cursor_at(point),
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
                        let rect = placement.gap_rect;
                        format!(
                            "{:.1},{:.1},{:.1},{:.1}",
                            rect.origin.x, rect.origin.y, rect.size.width, rect.size.height
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("|"),
            );
            fields.insert("hit".into(), hit.to_string());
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

    fn begin_pointer_interaction(&mut self, point: spool_domain::Point) {
        // A second mouse-down cannot replace a producer that still owns part of
        // the shared drag gate. Losing that producer would leave reconcile
        // gated indefinitely after the visible gesture ends.
        if self.drag.is_some() || self.split_handle_drag.is_active() {
            return;
        }
        let placements = self.current_split_handle_placements();
        if self.split_handle_drag.begin(point, &placements) {
            self.scheduler.set_gate(ReconcileGate::Dragging, false);
            self.refresh_pointer_cursor_at(point);
            return;
        }

        let standin = self.standins.stand_in_at(point).filter(|window_id| {
            self.engine
                .current_space_view()
                .is_some_and(|view| view.tree().find_leaf(*window_id).is_some())
        });
        if let Some(window_id) = standin {
            self.focus_window_in_current_space(window_id);
            self.activate_window(window_id);
            self.present_focus_backdrop();
        }
        let source_kind = if standin.is_some() {
            DragSource::StandIn
        } else {
            DragSource::Real
        };
        let Some(source_window) = standin.or_else(|| {
            let order = self.desktop.window_ids_at(point).unwrap_or_default();
            let tree = self.engine.current_space_view().map(|view| view.tree());
            tree.and_then(|tree| tiled_window_in_layer_order(&order, tree))
        }) else {
            return;
        };
        let gesture = DragGesture::begin(source_kind, Some(source_window), point);
        self.drag = Some(gesture);
        self.drag_gate.begin(source_kind);
        self.scheduler.set_gate(ReconcileGate::Dragging, false);
        self.update_drag_preview(point);
    }

    fn update_pointer_drag(&mut self, point: spool_domain::Point) {
        if self.split_handle_drag.is_active() {
            if let Some(change) = self.split_handle_drag.drag(point) {
                let min_size = self
                    .engine
                    .current_space_view()
                    .map(|view| view.tree().config.min_container_size);
                if let Some(min_size) = min_size {
                    self.engine.adjust_ratio(
                        change.split_id,
                        change.left_child_index,
                        change.delta,
                        min_size,
                        change.parent_rect,
                    );
                }
                let placements = self.current_split_handle_placements();
                if let Some(space) = self.engine.current_space() {
                    self.interaction
                        .update_split_handles_for_space(space, &placements);
                }
                self.present_focus_backdrop();
            }
        } else {
            if let Some(gesture) = self.drag.as_mut() {
                gesture.update_pointer(point);
            }
            self.update_drag_preview(point);
        }
        self.refresh_pointer_cursor_at(point);
    }

    fn end_pointer_interaction(&mut self, point: spool_domain::Point) {
        if self.split_handle_drag.end() {
            self.scheduler.set_gate(ReconcileGate::Dragging, true);
            self.refresh_pointer_cursor_at(point);
            self.apply_interactive_layout();
            return;
        }

        let Some(mut gesture) = self.drag.take() else {
            return;
        };
        gesture.release(point);
        if gesture.source() == DragSource::Real && !gesture.is_armed() && gesture.pointer_moved() {
            // AXWindowMoved and NSEvent mouse-up may be delivered by different
            // event sources in either order. The native drag producer ends at
            // mouse-up, so release its gate immediately while retaining only
            // the released gesture for the adjacent source-move fact.
            self.drag = None;
            self.pending_drag_release = Some(super::PendingDragRelease {
                gesture,
                expires_at: std::time::Instant::now() + super::DRAG_RELEASE_FACT_WINDOW,
            });
            self.drag_gate.end(DragSource::Real);
            self.scheduler
                .set_gate(ReconcileGate::Dragging, !self.drag_gate.is_closed());
            self.interaction.present_drag_target(None);
            self.refresh_pointer_cursor_at(point);
            return;
        }
        self.complete_pointer_drag(gesture, point);
    }

    fn complete_pointer_drag(&mut self, gesture: DragGesture, point: spool_domain::Point) {
        let target = self.drag_target_for(gesture, point);
        let drop_hit = target.is_some_and(|hit| hit.drop_zone.contains(point));
        let swapped = gesture.is_armed()
            && drop_hit
            && target.is_some_and(|hit| {
                gesture
                    .source_window()
                    .is_some_and(|source| self.engine.swap_windows(source, hit.window_id))
            });
        let missed_real_drag =
            gesture.is_armed() && gesture.source() == DragSource::Real && !swapped;
        self.drag = None;
        self.drag_gate.end(gesture.source());
        self.scheduler
            .set_gate(ReconcileGate::Dragging, !self.drag_gate.is_closed());
        if missed_real_drag {
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::ManualReconcile);
        }
        self.interaction.present_drag_target(None);
        if swapped {
            self.apply_interactive_layout();
        }
        self.refresh_pointer_cursor_at(point);
    }

    fn drag_target_for(
        &self,
        gesture: DragGesture,
        point: spool_domain::Point,
    ) -> Option<spool_domain::DragTarget> {
        let source = gesture.source_window()?;
        let display = self.target_display()?;
        let view = self.engine.current_space_view()?;
        let spec = InteractionPresentationSpec::default();
        drag_target_at(
            view.tree(),
            view.layout_memory(),
            point,
            source,
            display.frame,
            display.visible_frame,
            Size::new(spec.swap_drop_zone_width, spec.swap_drop_zone_height),
        )
    }

    pub(super) fn finish_pending_drag_as_miss(&mut self) {
        let Some(pending) = self.pending_drag_release.take() else {
            return;
        };
        if pending.gesture.window_move_was_suppressed() {
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::ManualReconcile);
            return;
        }
        let gesture = pending.gesture;
        let Some(released_at) = gesture.released_at() else {
            return;
        };
        self.complete_pointer_drag(gesture, released_at);
    }

    fn update_drag_preview(&mut self, point: spool_domain::Point) {
        let Some(gesture) = self.drag else {
            return;
        };
        if !gesture.is_armed() {
            self.interaction.present_drag_target(None);
            return;
        }
        let target = self.drag_target_for(gesture, point);
        self.interaction
            .present_drag_target(target.map(|hit| DragSwapPlacement {
                target_rect: hit.target_rect,
                drop_zone: hit.drop_zone,
                drop_active: hit.drop_zone.contains(point),
            }));
    }

    pub(super) fn note_suppressed_drag_window_moved(&mut self, window_id: WindowId) {
        if let Some(gesture) = self.drag.as_mut() {
            gesture.note_suppressed_window_moved(window_id);
            return;
        }
        if let Some(pending) = self.pending_drag_release.as_mut() {
            pending.gesture.note_suppressed_window_moved(window_id);
        }
    }

    pub(super) fn note_drag_window_moved(&mut self, window_id: WindowId) -> bool {
        if let Some(gesture) = self.drag.as_mut() {
            if gesture.source() != DragSource::Real || gesture.source_window() != Some(window_id) {
                return false;
            }
            gesture.note_window_moved(window_id);
            let released_at = gesture.released_at();
            let preview_at =
                released_at.or_else(|| gesture.is_armed().then_some(gesture.latest_pointer()));
            if let Some(released_at) = released_at {
                let gesture = self
                    .drag
                    .take()
                    .expect("the qualifying drag gesture remains active");
                self.complete_pointer_drag(gesture, released_at);
            } else if let Some(preview_at) = preview_at {
                self.update_drag_preview(preview_at);
            }
            return true;
        }

        let Some(pending) = self.pending_drag_release.take() else {
            return false;
        };
        let mut gesture = pending.gesture;
        if gesture.source_window() != Some(window_id) {
            self.pending_drag_release = Some(pending);
            return false;
        }
        gesture.note_window_moved(window_id);
        let released_at = gesture
            .released_at()
            .expect("a pending drag release retains its mouse-up point");
        self.complete_pointer_drag(gesture, released_at);
        true
    }

    fn refresh_pointer_cursor_at(&mut self, point: spool_domain::Point) {
        let cursor = self
            .split_handle_drag
            .cursor()
            .or_else(|| {
                split_handle_at(point, &self.current_split_handle_placements())
                    .map(PointerCursor::for_handle)
            })
            .unwrap_or(PointerCursor::Arrow);
        self.interaction.set_cursor(cursor);
    }

    fn current_split_handle_placements(&self) -> Vec<spool_domain::SplitHandlePlacement> {
        let Some(display) = self.target_display() else {
            return Vec::new();
        };
        let Some(view) = self.engine.current_space_view() else {
            return Vec::new();
        };
        split_handle_placements(view.tree(), display.visible_frame)
    }

    pub(super) fn expire_pending_drag_release(&mut self) {
        if self
            .pending_drag_release
            .as_ref()
            .is_none_or(|pending| std::time::Instant::now() < pending.expires_at)
        {
            return;
        }
        let pending = self
            .pending_drag_release
            .take()
            .expect("an expired pending drag release remains present");
        if pending.gesture.window_move_was_suppressed() {
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::ManualReconcile);
        }
    }

    pub(super) fn cancel_drag_for_window(&mut self, window_id: WindowId) {
        if self
            .pending_drag_release
            .as_ref()
            .is_some_and(|pending| pending.gesture.source_window() == Some(window_id))
        {
            self.pending_drag_release = None;
        }
        let Some(gesture) = self.drag else {
            return;
        };
        if gesture.source_window() != Some(window_id) {
            return;
        }
        self.drag = None;
        self.drag_gate.end(gesture.source());
        self.scheduler
            .set_gate(ReconcileGate::Dragging, !self.drag_gate.is_closed());
        self.interaction.present_drag_target(None);
        self.interaction.set_cursor(PointerCursor::Arrow);
    }

    pub(super) fn cancel_all_pointer_interactions(&mut self) {
        self.drag = None;
        self.pending_drag_release = None;
        self.drag_gate = SharedDragGate::default();
        self.split_handle_drag.end();
        self.scheduler.set_gate(ReconcileGate::Dragging, true);
        self.interaction.present_drag_target(None);
        self.interaction.update_split_handles(&[]);
        self.interaction.set_cursor(PointerCursor::Arrow);
    }
}
