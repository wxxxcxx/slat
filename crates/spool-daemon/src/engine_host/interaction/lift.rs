//! The Slot Drag's lifted stand-in follow (`.scratch/window-drag-redesign/`
//! spec §2.2).
//!
//! `interaction/drag.rs` owns the pointer gesture; this module owns what the
//! gesture does to the source window's frames, the same split
//! `interaction/split.rs` uses for the Split Handle:
//!
//! - [`EngineHost::begin_slot_drag_lift`]: MouseDown covers the source window
//!   with a Transition stand-in, parks the real window, lowers the cover's
//!   opacity to the lift alpha and raises the cover at the pointer as a 95%
//!   copy of the source Slot.
//! - [`EngineHost::update_slot_drag_lift`]: each drag tick moves only the
//!   cover, through `follow_stand_in_frame`, so a snapshot worker `Ready`
//!   re-presents it where the pointer is and a `ResizeRequest` cannot park
//!   the real window a second time.
//! - [`EngineHost::land_slot_drag_lift`]: release and cancel restore the
//!   cover's opacity and the parking linkage, fly the cover from where the
//!   pointer left it to its landing Slot, and let the layout pass land the
//!   real window under the fading cover.
//!
//! The lift never touches the target window: the drop feedback is the
//! Floating Overlay's veil, outline and swap badge (spec §2.3), so crossing a
//! target costs no stand-in switch.

use super::*;
use spool_domain::{
    FrameTransition, Point, Rect, SlotDragLiftSpec, StandInMode, TransitionKind, WriteIntent,
    calculate_offscreen_rect, cover_transition,
};

/// The lifted source window of one active Slot Drag: where its Slot was, where
/// the pointer grabbed it, and whether its real window was already parked.
#[derive(Debug, Clone, Copy)]
pub(in crate::engine_host) struct SlotDragLift {
    space: SpaceId,
    window_id: LogicalWindowId,
    /// The source Slot's rect before the lift: the rect a cancelled drag
    /// flies back to and the rest frame the landing restores.
    slot_rect: Rect,
    /// The pointer's offset from the Slot's origin at MouseDown, so the
    /// cover keeps the grab point under the pointer.
    grab_offset: Point,
    /// Whether the window already showed a Resident proxy at MouseDown: a
    /// resident cover keeps its own mode and the real window stays parked.
    resident: bool,
    lift: SlotDragLiftSpec,
}

impl SlotDragLift {
    /// The cover's rect while it follows `point`: the source Slot scaled about
    /// its centre by the lift scale, positioned so the grab point stays under
    /// the pointer. Pure, so the follow geometry is asserted without a host.
    pub(super) fn frame_at(&self, point: Point) -> Rect {
        let scaled = self.slot_rect.scaled_about_center(self.lift.scale);
        Rect::new(
            point.x - self.grab_offset.x * self.lift.scale,
            point.y - self.grab_offset.y * self.lift.scale,
            scaled.size.width,
            scaled.size.height,
        )
    }
}

/// What the release or cancel of a Slot Drag owes the lifted source window.
#[derive(Debug, Clone, Copy)]
pub(in crate::engine_host) struct SlotDragLanding {
    pub(in crate::engine_host) window_id: LogicalWindowId,
    space: SpaceId,
    /// The cover's frame when the drag let go: the flight's takeoff.
    pub(in crate::engine_host) from: Rect,
    /// The source Slot at MouseDown: where a miss or a cancel sends the real
    /// window when the tree can no longer answer.
    pub(in crate::engine_host) home: Rect,
    /// Whether the real window was parked before the drag: a Resident cover
    /// lands through the presentation's begin leg, a lifted real window
    /// through the write-through set.
    pub(in crate::engine_host) resident: bool,
}

impl SlotDragLanding {
    /// The Space the drag armed in; the landing reads its layout memory.
    pub(in crate::engine_host) const fn space(&self) -> SpaceId {
        self.space
    }
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Cover, park and raise the source window at MouseDown. An in-flight
    /// stand-in timeline of the source is taken over where it currently sits,
    /// never landed; a Resident proxy skips the park and keeps its cover.
    pub(in crate::engine_host) fn begin_slot_drag_lift(&mut self, slot_drag: &SlotDragState) {
        let Some(display) = self.target_display() else {
            return;
        };
        let Some(space) = self.spaces.current_space() else {
            return;
        };
        let window_id = slot_drag.source_window();
        let Some(view) = self.spaces.current_view() else {
            return;
        };
        let memory = view.layout_memory();
        let resident = memory.has_standin_proxy(window_id);
        let grab = slot_drag.grab_point();
        let lift = SlotDragLiftSpec::default();
        let slot_rect = slot_drag.source_slot_rect();
        let state = SlotDragLift {
            space,
            window_id,
            slot_rect,
            grab_offset: Point::new(grab.x - slot_rect.origin.x, grab.y - slot_rect.origin.y),
            resident,
            lift,
        };
        // The gesture owns the cover from here: any timeline an earlier
        // animated write started is dropped without landing the real window.
        let in_flight = self.has_stand_in_frame_animation(window_id)
            || self.presentation.animated_windows().contains(&window_id);
        if in_flight {
            self.forget_stand_in_frame_animation(window_id);
            self.presentation.abandon(window_id);
        }
        if !resident {
            if !in_flight {
                cover_transition(window_id, slot_rect, slot_rect, self.standins.as_mut());
                self.park_lifted_source(window_id, slot_rect, &display);
            } else {
                // The cover is already up: only its mode changes — no
                // present, no park, no landing of the real window mid-gesture.
                self.standins.set_mode(window_id, StandInMode::Transition);
            }
        } else {
            self.standins.set_mode(window_id, StandInMode::Transition);
        }
        // No snapshot worker `ResizeRequest` may park the real window behind
        // the cover while the drag holds it (split-handle-polish ticket 01's
        // rule, applied to the Slot Drag's own set).
        self.standins
            .set_slot_drag_follow_suppressed(&BTreeSet::from([window_id]));
        self.standins.set_stand_in_opacity(window_id, lift.alpha);
        if !self
            .standins
            .follow_stand_in_frame(window_id, state.frame_at(grab))
        {
            self.report_error("slot drag lift cover refused", window_id.0.to_string());
        }
        self.slot_drag_lift = Some(state);
    }

    /// Park the lifted source's real window offscreen and arm the echo ledger
    /// for the write, exactly like the Split Handle's park.
    fn park_lifted_source(
        &mut self,
        window_id: LogicalWindowId,
        slot_rect: Rect,
        display: &spool_domain::DisplayInfo,
    ) {
        let Some(surface) = self.active_surface(window_id) else {
            return;
        };
        let park_at = calculate_offscreen_rect(
            slot_rect.size,
            display.visible_frame,
            self.spaces.config().offscreen_corner,
        );
        match self.writer.write(surface, WriteIntent::park(park_at)) {
            Ok(()) => {
                self.echo_ledger.arm_pass_writes(
                    Instant::now(),
                    &[(
                        surface,
                        FrameTransition {
                            from: Some(slot_rect),
                            to: park_at,
                            kind: TransitionKind::Instant,
                        },
                    )],
                );
            }
            Err(error) => {
                self.report_error("slot drag lift park write refused", error.to_string());
            }
        }
    }

    /// Move the lifted cover to the pointer. This is the only write of a drag
    /// tick: no real-window write, no EUI.
    pub(in crate::engine_host) fn update_slot_drag_lift(&mut self, point: Point) {
        let Some(lift) = self.slot_drag_lift else {
            return;
        };
        if !self
            .standins
            .follow_stand_in_frame(lift.window_id, lift.frame_at(point))
        {
            self.report_error("slot drag lift cover refused", lift.window_id.0.to_string());
        }
    }

    /// End the lift at `point`: restore the cover's opacity and the parking
    /// linkage, then hand back what the landing owes the window. The cover
    /// itself stays where the pointer left it until the landing flies it.
    pub(in crate::engine_host) fn end_slot_drag_lift(
        &mut self,
        point: Option<Point>,
    ) -> Option<SlotDragLanding> {
        let lift = self.slot_drag_lift.take()?;
        // The release (or cancel) is the one event that restores the real
        // window's linkage; from here the snapshot worker may park it again.
        self.standins
            .set_slot_drag_follow_suppressed(&BTreeSet::new());
        self.standins.set_stand_in_opacity(lift.window_id, 1.0);
        let from = point
            .map(|point| lift.frame_at(point))
            .unwrap_or(lift.slot_rect);
        Some(SlotDragLanding {
            window_id: lift.window_id,
            space: lift.space,
            from,
            home: lift.slot_rect,
            resident: lift.resident,
        })
    }

    /// Swap the dragged source with `target`'s window. Focus Owner stores the
    /// source WindowID, so the exchange keeps focus following the dragged
    /// content without activation. `false` when there is no target or the
    /// chain refused, which sends the lift home.
    pub(in crate::engine_host) fn swap_slot_drag_windows(
        &mut self,
        slot_drag: &SlotDragState,
        target: Option<SlotDragTarget>,
    ) -> bool {
        match target {
            Some(SlotDragTarget { window_id, .. }) => self
                .spaces
                .swap_windows(slot_drag.source_window(), window_id),
            None => false,
        }
    }

    /// Land a released or canceled Slot Drag's lifted source window.
    ///
    /// The lift parked the source's real window, and every layout pass deferred
    /// while the drag was live, so the landing is the first write either side
    /// sees. A swap runs the command pass with the source written through —
    /// it is already covered and parked, so it lands directly while the target
    /// animates into the source's old Slot. A miss or a cancel changes no
    /// layout: the real window is simply written back to its own Slot. Either
    /// way the cover then flies from where the pointer let go to the rect the
    /// real window landed on, and the write's restore fade withdraws it.
    pub(in crate::engine_host) fn land_slot_drag(
        &mut self,
        landing: Option<SlotDragLanding>,
        swapped: bool,
    ) {
        let Some(landing) = landing else {
            if swapped {
                let _ = self.apply_interactive_layout();
            }
            return;
        };
        let space = landing.space();
        let source = landing.window_id;
        if !landing.resident {
            if swapped {
                // The lift is taken, so the pass's deferral no longer holds.
                match self.target_display() {
                    Some(display) => {
                        let _ = self.apply_interactive_layout_for(
                            &display,
                            spool_domain::PassOrigin::Command,
                            &BTreeSet::from([source]),
                        );
                    }
                    None => self.report_error(
                        "slot drag landing deferred: no readable display",
                        source.0.to_string(),
                    ),
                }
            } else {
                let home = self.slot_rect_of(space, source).unwrap_or(landing.home);
                let registry =
                    crate::engine_host::writers::registry_writer(&self.writer, &self.identity);
                if self.spaces.land_transition_window(
                    space,
                    source,
                    home,
                    &registry,
                    &self.desktop_diagnostics,
                    self.standins.as_mut(),
                    None,
                ) {
                    self.arm_landing_echo(source, home);
                } else {
                    self.report_error("slot drag landing write refused", source.0.to_string());
                    return;
                }
            }
        }
        // The pass (or the write above) has put the source on a Slot: read it
        // from the tree, the one fact that cannot lag a write.
        if let Some(target) = self.slot_rect_of(space, source) {
            self.fly_slot_drag_landing(&landing, target);
        }
        self.present_current_interaction();
    }

    /// The Slot a window's content occupies right now, from the current tree.
    fn slot_rect_of(&self, space: SpaceId, window_id: LogicalWindowId) -> Option<Rect> {
        let view = self.spaces.view(space)?;
        let tree = view.spine_tree();
        let (node, _) = tree.find_leaf(window_id)?;
        let display = self.target_display()?;
        tree.compute_layout(display.visible_frame)
            .get(&node)
            .copied()
    }

    fn arm_landing_echo(&mut self, window_id: LogicalWindowId, target: Rect) {
        if let Some(surface) = self.active_surface(window_id) {
            self.echo_ledger.arm_pass_writes(
                Instant::now(),
                &[(
                    surface,
                    FrameTransition {
                        from: None,
                        to: target,
                        kind: TransitionKind::Instant,
                    },
                )],
            );
        }
    }

    /// Fly the landed cover from where the drag let go to the rect the layout
    /// pass gave its window, and let the pass's own restore fade withdraw it.
    /// A refused flight is reported and leaves the cover to the fade alone.
    fn fly_slot_drag_landing(&mut self, landing: &SlotDragLanding, to: Rect) {
        if landing.from == to {
            return;
        }
        self.standins
            .begin_stand_in_frame_timeline(landing.window_id, to);
        let duration_ms = SlotDragLiftSpec::default().landing_duration_ms;
        if !self
            .standins
            .animate_stand_in_frame(landing.window_id, to, duration_ms)
        {
            self.standins.end_stand_in_frame_timeline(landing.window_id);
            self.report_error(
                "slot drag landing flight refused",
                landing.window_id.0.to_string(),
            );
        }
    }
}
