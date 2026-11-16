use super::EngineHost;
use spool_domain::{
    DiagnosticsReporting, DisplayAndSpaceReading, DragGesture, DragSource, PointerCursor,
    PointerEvent, PointerReading, ReconcileGate, SharedDragGate, WindowId, WindowReading,
    WindowWriting, container_under, split_handle_at, split_handle_placements,
    tiled_window_in_layer_order,
};

impl<D, W, G> EngineHost<D, W, G>
where
    D: WindowReading + DisplayAndSpaceReading + PointerReading,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(crate) fn on_pointer_event(&mut self, event: PointerEvent) {
        if !self.desktop_io_enabled || !self.engine.tiling_enabled() {
            return;
        }
        match event {
            PointerEvent::MouseDown { modifiers, .. } => {
                self.begin_pointer_interaction(modifiers);
            }
            PointerEvent::MouseMoved { .. } => self.refresh_pointer_cursor(),
            PointerEvent::MouseDragged { .. } => self.update_pointer_drag(),
            PointerEvent::MouseUp { .. } => self.end_pointer_interaction(),
        }
    }

    fn begin_pointer_interaction(&mut self, modifiers: spool_domain::KeyModifiers) {
        let Some(point) = self.pointer_location() else {
            return;
        };
        let placements = self.current_split_handle_placements();
        if self.split_handle_drag.begin(point, &placements) {
            self.scheduler.set_gate(ReconcileGate::Dragging, false);
            self.refresh_pointer_cursor();
            return;
        }

        let standin = self
            .standins
            .stand_in_at(point)
            .filter(|window_id| self.engine.model().tree.find_leaf(*window_id).is_some());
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

    fn update_pointer_drag(&mut self) {
        let Some(point) = self.pointer_location() else {
            return;
        };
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
        self.refresh_pointer_cursor();
    }

    fn end_pointer_interaction(&mut self) {
        let Some(point) = self.pointer_location() else {
            self.cancel_all_pointer_interactions();
            return;
        };
        if self.split_handle_drag.end() {
            self.scheduler.set_gate(ReconcileGate::Dragging, true);
            self.refresh_pointer_cursor();
            self.apply_current_layout();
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
            self.scheduler
                .mark_dirty(spool_domain::DirtyReason::ManualReconcile);
        }
        self.refresh_pointer_cursor();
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

    fn refresh_pointer_cursor(&mut self) {
        let cursor = self
            .split_handle_drag
            .cursor()
            .or_else(|| {
                let point = self.pointer_location()?;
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

    fn pointer_location(&self) -> Option<spool_domain::Point> {
        match self.desktop.pointer_location() {
            Ok(point) => Some(point),
            Err(error) => {
                self.report_error("pointer location unreadable", error.to_string());
                None
            }
        }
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
