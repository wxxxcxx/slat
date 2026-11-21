use super::EngineHost;
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, PointerCursor, PointerEvent, ReconcileGate,
    WindowWriting, split_handle_at, split_handle_placements,
};

impl<D, W, G> EngineHost<D, W, G>
where
    D: super::EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_pointer_event(&mut self, event: PointerEvent) {
        if !self.desktop_io_enabled || !self.engine.effective_tiling_enabled() {
            return;
        }
        self.report_probe_pointer_event(&event);
        match event {
            PointerEvent::MouseDown { point, .. } => self.begin_pointer_interaction(point),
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
        // Split handles are the only pointer interaction owned by chain layout.
        // Ordinary window drags remain native application/macOS input.
        if self.split_handle_drag.is_active() {
            return;
        }
        let placements = self.current_split_handle_placements();
        if self.split_handle_drag.begin(point, &placements) {
            self.split_handle_profile_changed = false;
            self.scheduler.set_gate(ReconcileGate::Dragging, false);
            self.refresh_pointer_cursor_at(point);
            return;
        }
        if let Some(window_id) = self.standins.stand_in_at(point) {
            self.focus_window_in_current_space(window_id);
            self.activate_window(window_id);
            self.present_focus_backdrop();
        }
    }

    fn update_pointer_drag(&mut self, point: spool_domain::Point) {
        if self.split_handle_drag.is_active()
            && let Some(change) = self.split_handle_drag.drag(point)
        {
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
            self.present_focus_backdrop();
        }
        self.refresh_pointer_cursor_at(point);
    }

    fn end_pointer_interaction(&mut self, point: spool_domain::Point) {
        let profile_changed = self.split_handle_profile_changed;
        self.split_handle_profile_changed = false;
        if self.split_handle_drag.end() {
            self.scheduler.set_gate(ReconcileGate::Dragging, true);
            self.refresh_pointer_cursor_at(point);
            self.apply_interactive_layout();
            if profile_changed {
                self.persist_slot_profiles();
            }
        }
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
        let tree = view.spine_tree();
        split_handle_placements(&tree, display.visible_frame)
    }

    pub(super) fn cancel_all_pointer_interactions(&mut self) {
        if self.split_handle_profile_changed {
            self.persist_slot_profiles();
        }
        self.split_handle_drag.end();
        self.split_handle_profile_changed = false;
        self.scheduler.set_gate(ReconcileGate::Dragging, true);
        self.interaction.present_drag_target(None);
        self.interaction.update_split_handles(&[]);
        self.interaction.set_cursor(PointerCursor::Arrow);
    }
}
