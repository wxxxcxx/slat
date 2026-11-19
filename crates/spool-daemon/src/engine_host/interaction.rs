use super::EngineHost;
use spool_domain::{
    DiagnosticEvent, DiagnosticsReporting, DragGesture, DragSource, PointerCursor, PointerEvent,
    ReconcileGate, SharedDragGate, WindowId, WindowWriting, container_under, split_handle_at,
    split_handle_placements, tiled_window_in_layer_order,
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
            PointerEvent::MouseDown {
                modifiers, point, ..
            } => self.begin_pointer_interaction(point, modifiers),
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

    fn begin_pointer_interaction(
        &mut self,
        point: spool_domain::Point,
        modifiers: spool_domain::KeyModifiers,
    ) {
        let placements = self.current_split_handle_placements();
        if self.split_handle_drag.begin(point, &placements) {
            self.scheduler.set_gate(ReconcileGate::Dragging, false);
            self.refresh_pointer_cursor_at(point);
            return;
        }

        let standin = self
            .standins
            .stand_in_at(point)
            .filter(|window_id| self.engine.model().tree.find_leaf(*window_id).is_some());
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
        let source_window = standin.or_else(|| {
            let order = self.desktop.window_ids_at(point).unwrap_or_default();
            tiled_window_in_layer_order(&order, &self.engine.model().tree)
        });
        let gesture = DragGesture::begin(source_kind, source_window, modifiers);
        self.drag = Some(gesture);
        self.drag_gate.begin(source_kind);
        self.scheduler.set_gate(ReconcileGate::Dragging, false);
        self.update_drag_preview(point);
    }

    fn update_pointer_drag(&mut self, point: spool_domain::Point) {
        if self.split_handle_drag.is_active() {
            if let Some(change) = self.split_handle_drag.drag(point) {
                let min_size = self.engine.model().tree.config.min_container_size;
                self.engine.model_mut().tree.adjust_ratio(
                    change.split_id,
                    change.left_child_index,
                    change.delta,
                    min_size,
                    change.parent_rect,
                );
                let placements = self.current_split_handle_placements();
                if let Some(space) = self.engine.current_space() {
                    self.interaction
                        .update_split_handles_for_space(space, &placements);
                }
                self.present_focus_backdrop();
            }
        } else {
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

        let Some(gesture) = self.drag.take() else {
            return;
        };
        let target = gesture.source_window().and_then(|source| {
            let display = self.target_display()?;
            container_under(
                &self.engine.model().tree,
                point,
                source,
                display.frame,
                display.visible_frame,
            )
        });
        let swapped = gesture.is_armed()
            && target.is_some_and(|hit| {
                gesture.source_window().is_some_and(|source| {
                    self.engine
                        .model_mut()
                        .tree
                        .swap_windows(source, hit.window_id)
                })
            });

        self.drag_gate.end(gesture.source());
        self.scheduler
            .set_gate(ReconcileGate::Dragging, !self.drag_gate.is_closed());
        self.interaction.present_drag_target(None);
        if swapped {
            self.apply_interactive_layout();
        }
        self.refresh_pointer_cursor_at(point);
    }

    fn update_drag_preview(&mut self, point: spool_domain::Point) {
        let Some(gesture) = self.drag else {
            return;
        };
        let Some(source) = gesture.source_window().filter(|_| gesture.is_armed()) else {
            self.interaction.present_drag_target(None);
            return;
        };
        let Some(display) = self.target_display() else {
            self.interaction.present_drag_target(None);
            return;
        };
        let target = container_under(
            &self.engine.model().tree,
            point,
            source,
            display.frame,
            display.visible_frame,
        );
        self.interaction
            .present_drag_target(target.map(|hit| hit.rect));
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
        split_handle_placements(&self.engine.model().tree, display.visible_frame)
    }

    pub(super) fn cancel_drag_for_window(&mut self, window_id: WindowId) {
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
    }

    pub(super) fn cancel_all_pointer_interactions(&mut self) {
        self.drag = None;
        self.drag_gate = SharedDragGate::default();
        self.split_handle_drag.end();
        self.scheduler.set_gate(ReconcileGate::Dragging, true);
        self.interaction.present_drag_target(None);
        self.interaction.update_split_handles(&[]);
        self.interaction.set_cursor(PointerCursor::Arrow);
    }
}
