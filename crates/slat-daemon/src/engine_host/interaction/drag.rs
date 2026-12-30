use super::*;

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    pub(in crate::engine_host) fn begin_slot_drag_at(
        &mut self,
        origin: slat_domain::PointerOrigin,
        point: slat_domain::Point,
    ) -> Option<SlotDragState> {
        let debug = crate::debug_seam::pointer_debug_enabled();
        if origin != slat_domain::PointerOrigin::Local {
            if debug {
                self.debug_pointer_stage("origin-not-local", origin, point, None);
            }
            return None;
        }
        let Some(space) = self.spaces.current_space() else {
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
            let Some(view) = self.spaces.current_view() else {
                if debug {
                    self.debug_pointer_stage("no-space-view", origin, point, Some(space));
                }
                return None;
            };
            (
                view.spine_tree(),
                view.layout_memory().clone(),
                view.focus_owner(self.focus_event()),
                view.slot_profile().clone(),
                view.floating_layer().order().to_vec(),
            )
        };
        let presentation = InteractionPresentationSpec::default();
        // The press lands on the bar of the Slot under the pointer; a stale
        // fact is re-resolved here so a press never arms the wrong Slot
        // (ADR-0043 §5, ticket 142).
        self.refresh_slot_handle_hovered(point);
        if self.overlay_reveal.pointer_blocked() {
            // The pointer rests on a floating or foreign window: ADR-0043 §2
            // gives that window the judgement, so no bar behind it is
            // pressable either.
            if debug {
                self.debug_pointer_stage("pointer-on-foreign-window", origin, point, Some(space));
            }
            return None;
        }
        let hovered = self.slot_handle_hovered();
        let Some(handle) = SlotDragState::handle_placement_for(
            space,
            &tree,
            hovered,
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
        // The gesture owns the frames from here: any frame timeline an earlier
        // animated layout write started is stopped and its flight lands at its
        // own target, and the drag's own release pass writes through or
        // registers again (Item #155).
        self.settle_frame_animations_for_gesture("slot drag started");
        if debug {
            self.debug_pointer_stage("armed", origin, point, Some(space));
        }
        let slot_drag = SlotDragState::begin(
            point,
            slat_domain::SlotDragContext {
                space_id: space,
                tree: &tree,
                memory: &memory,
                focus_owner,
                hovered_source: hovered,
                profile: &profile,
                screen_bounds: display.visible_frame,
                presentation,
                windows_front_to_back: &windows_front_to_back,
            },
        )?;
        // The source window rises with the pointer as a lifted cover
        // (`.scratch/window-drag-redesign/spec.md` §2.2): its real window
        // parks, so nothing below may write it until the release.
        self.begin_slot_drag_lift(&slot_drag);
        Some(slot_drag)
    }
    fn slot_drag_windows_front_to_back(
        &mut self,
        display: &slat_domain::DisplayInfo,
        floating_ids: &[slat_domain::LogicalWindowId],
        memory: &slat_domain::LayoutMemory,
    ) -> Option<Vec<slat_domain::SlotDragWindowRect>> {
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
                let logical = self.resolve_surface_unowned(window.id);
                Some(slat_domain::SlotDragWindowRect {
                    window_id: logical,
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
                    slat_domain::SlotDragWindowRect {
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
                slat_domain::DiagnosticLevel::Notice,
                "pointer slot drag inventory",
                fields,
                std::collections::BTreeMap::new(),
            ));
        }
        Some(windows)
    }
    pub(in crate::engine_host) fn update_pointer_drag(&mut self, point: slat_domain::Point) {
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
                self.update_slot_drag_lift(point);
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
            let space = self.spaces.current_space();
            let valid =
                space.is_some_and(|space| self.split_handle_drag.is_valid_for(space, &placements));
            if !valid {
                self.cancel_split_handle_drag();
            } else if let Some(change) = self.split_handle_drag.drag(point) {
                let min_size = self
                    .spaces
                    .current_view()
                    .map(|view| view.spine_tree().config.min_container_size);
                if let Some(min_size) = min_size {
                    let changed = self.spaces.adjust_ratio(
                        change.split_id,
                        change.left_child_index,
                        change.delta,
                        min_size,
                        change.parent_rect,
                    );
                    self.split_handle_profile_changed |= changed;
                }
                self.update_split_handle_follow();
                let placements = self.current_split_handle_placements();
                if let Some(space) = self.spaces.current_space() {
                    self.present_split_handles_with_divider_state(space, &placements);
                }
                self.present_backdrop();
            }
        }
        self.refresh_pointer_cursor_at(point);
    }
    pub(in crate::engine_host) fn end_pointer_interaction(
        &mut self,
        point: slat_domain::Point,
        now: Instant,
    ) {
        if self.finish_standin_control_press_at(point, now) {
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
                    slat_domain::DiagnosticLevel::Notice,
                    "pointer slot drag release",
                    fields,
                    std::collections::BTreeMap::new(),
                ));
            }
            self.slot_drag_hover = None;
            self.set_drag_producer(DragGateProducer::SlotDrag, false);
            // The drag retracted the handle (§2.1): re-judge the pointer before
            // the next presentation so it returns to hover in the frame the
            // drag ends, not one delivery later.
            self.overlay_pointer_moved(point, now);
            let landing = self.end_slot_drag_lift(Some(point));
            let swapped = self.swap_slot_drag_windows(&slot_drag, target);
            self.land_slot_drag(landing, swapped);
            return;
        }

        if self.split_handle_drag.is_active() {
            self.end_split_handle_drag(point, now);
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

    pub(in crate::engine_host) fn refresh_pointer_cursor_at(&mut self, point: slat_domain::Point) {
        let cursor = if self.controls.pressed().is_some() {
            PointerCursor::Arrow
        } else if self.slot_drag.is_some() {
            PointerCursor::ClosedHand
        } else if self.split_handle_drag.is_active() {
            // A live Split Handle gesture owns the pointer: the drag's own
            // axis decides the cursor, whatever the occlusion verdict says.
            self.split_handle_drag
                .cursor()
                .unwrap_or(PointerCursor::Arrow)
        } else {
            self.idle_pointer_cursor_at(point)
        };
        self.presentation_port.set_cursor(cursor);
    }

    /// The cursor for a pointer that no gesture owns: the Split Divider the
    /// pointer reveals, else the revealed Slot Drag Handle, else the arrow.
    pub(in crate::engine_host) fn idle_pointer_cursor_at(
        &self,
        point: slat_domain::Point,
    ) -> PointerCursor {
        // `.scratch/split-divider/spec.md`: only hot-zone pixels no window
        // covers take the resize cursor. A pointer over a covered pixel is
        // over the window above the divider, so it keeps the arrow and its
        // click falls through.
        let resize = self
            .current_split_handle_placements()
            .iter()
            .find(|placement| self.overlay_reveal.divider_reveals_at(placement, point))
            .map(PointerCursor::for_handle);
        resize
            .or_else(|| {
                // ADR-0043 §5 (ticket 02): the handle's cursor follows the
                // reveal verdict, not the raw placement rectangle. A hidden
                // handle gives no directional cursor, so leaving the visible
                // region restores the arrow instead of sticking to the open
                // hand.
                self.current_slot_drag_handle_placement()
                    .filter(|_| self.overlay_reveal.slot_accepts_drag_at(point))
                    .map(|_| PointerCursor::OpenHand)
            })
            .unwrap_or(PointerCursor::Arrow)
    }

    pub(in crate::engine_host) fn current_split_handle_placements(
        &self,
    ) -> Vec<slat_domain::SplitHandlePlacement> {
        let Some(display) = self.target_display() else {
            return Vec::new();
        };
        self.split_handle_placements_for(&display)
    }

    pub(in crate::engine_host) fn split_handle_placements_for(
        &self,
        display: &slat_domain::DisplayInfo,
    ) -> Vec<slat_domain::SplitHandlePlacement> {
        let Some(view) = self.spaces.current_view() else {
            return Vec::new();
        };
        let tree = view.spine_tree();
        split_handle_placements(&tree, display.visible_frame)
    }

    pub(crate) fn current_slot_drag_handle_placement(
        &self,
    ) -> Option<slat_domain::SlotDragHandlePlacement> {
        let display = self.target_display()?;
        self.current_slot_drag_handle_placement_on(&display)
    }

    /// The focused or hovered Slot's handle placement against a display the
    /// caller already read, so one tick shares its single display query.
    pub(in crate::engine_host) fn current_slot_drag_handle_placement_on(
        &self,
        display: &slat_domain::DisplayInfo,
    ) -> Option<slat_domain::SlotDragHandlePlacement> {
        let space = self.spaces.current_space()?;
        let view = self.spaces.current_view()?;
        let tree = view.spine_tree();
        SlotDragState::handle_placement_for(
            space,
            &tree,
            self.slot_handle_hovered(),
            view.focus_owner(self.focus_event()),
            display.visible_frame,
            InteractionPresentationSpec::default(),
        )
    }

    pub(in crate::engine_host) fn slot_drag_is_current(&self, slot_drag: &SlotDragState) -> bool {
        let Some(space) = self.spaces.current_space() else {
            return false;
        };
        let Some(view) = self.spaces.current_view() else {
            return false;
        };
        let tree = view.spine_tree();
        slot_drag.is_valid(space, &tree, view.slot_profile())
    }

    pub(in crate::engine_host) fn cancel_slot_drag(&mut self) {
        let canceled_space = self.slot_drag.as_ref().map(SlotDragState::space_id);
        let had_divider_verdict = self.overlay_reveal.dividers_have_state();
        self.slot_drag = None;
        self.slot_drag_hover = None;
        let landing = self.end_slot_drag_lift(None);
        // A canceled gesture owns no reveal context any more: one reset for
        // both members (Q8), so the Slot cannot keep a frozen verdict the
        // gesture left behind. `present_backdrop` re-judges the pointer below.
        self.reset_overlay_reveal_context();
        // The dropped Divider verdicts must not stay painted: repaint the
        // current Space's lines as `Idle` when any verdict was on screen.
        if had_divider_verdict && let Some(space) = self.spaces.current_space() {
            let placements = self.current_split_handle_placements();
            self.present_split_handles_with_divider_state(space, &placements);
        }
        // A Space switch hides the canceled Space's overlay before the next
        // presentation pass. Clear its surfaces now so a stale drag outline is
        // never revealed when the user returns.
        if let Some(space) = canceled_space {
            self.presentation_port.sync_backdrop(Some(space), &[]);
        }
        self.present_backdrop();
        self.set_drag_producer(DragGateProducer::SlotDrag, false);
        // A cancel flies the lifted cover home and restores the real window;
        // the cursor is restored last so it is the final pointer delivery.
        self.land_slot_drag(landing, false);
        self.presentation_port.set_cursor(PointerCursor::Arrow);
    }

    /// Lands the Split Handle release commit (ADR-0044 §6): the gesture
    /// updated only ratios and the handle overlay and
    /// wrote no real windows, so the MouseUp pass is the first and only
    /// layout write of the whole episode. The pass runs with
    /// `PassOrigin::SplitHandleRelease`, which the presentation maps onto the
    /// ADR-0044 §1 dual path — windows whose new frame does not fit their
    /// current real frame park and fly, windows that fit direct-write with
    /// the system tween.
    pub(in crate::engine_host) fn cancel_pointer_interactions_not_visible(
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
    pub(in crate::engine_host) fn cancel_all_pointer_interactions(&mut self) {
        self.release_native_press(
            "native drag press canceled",
            Some("all pointer interactions canceled"),
        );
        self.hide_standin_controls();
        self.cancel_split_handle_drag();
        self.slot_drag = None;
        self.slot_drag_hover = None;
        // The lifted cover goes with its gesture; its parked real window is
        // written back to its Slot.
        let landing = self.end_slot_drag_lift(None);
        self.land_slot_drag(landing, false);
        self.set_drag_producer(DragGateProducer::SlotDrag, false);
        self.present_backdrop();
        self.presentation_port.set_cursor(PointerCursor::Arrow);
    }
}
