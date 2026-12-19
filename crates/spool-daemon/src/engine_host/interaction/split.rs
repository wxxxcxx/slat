//! Split Handle drag lifecycle and the Split Divider's hover verdict.
//!
//! `interaction/drag.rs` owns the pointer gestures (`begin_slot_drag_at`,
//! `update_pointer_drag`, `end_pointer_interaction`, the cursor chain). The
//! Split Handle gesture needs its own steps that read and write the Split
//! Divider hover presenter and the stand-in follow state, so they live here
//! where the gesture's whole lifecycle is visible:
//!
//! - [`EngineHost::begin_split_handle_follow`]: MouseDown covers the dragged
//!   Split's cascade with Transition stand-ins and parks the real windows
//!   (resident proxies skip the park), taking over any running stand-in
//!   timeline without landing the real window.
//! - [`EngineHost::update_split_handle_follow`]: each drag tick writes only the
//!   stand-in frames; no real-window AX write and no EUI operation.
//! - [`EngineHost::settle_split_handle_follow`]: release and cancel settle each
//!   window on the final Slot geometry — `Unpark` and hide the stand-in when
//!   the target fits, or switch/keep `Resident` when it does not.
//! - [`EngineHost::end_split_handle_drag`]: the release — ends the drag,
//!   re-judges the pointer through the one `OverlayReveal` seam (a release on
//!   the seam returns to `Hover`), settles the follow windows and persists a
//!   changed ratio profile.
//! - [`EngineHost::cancel_split_handle_drag`]: every cancellation path —
//!   restores the pre-drag Slot Profile, settles the stand-ins to that layout,
//!   and resets the reveal context.

use super::*;
use spool_domain::{
    FrameTransition, Rect, SlotProfile, StandInContent, StandInMode, TransitionKind, WindowLimits,
    WriteIntent, accommodates, calculate_offscreen_rect, cover_transition,
};

/// One dragged cascade window covered by the Split Handle drag.
#[derive(Debug, Clone, Copy)]
pub(in crate::engine_host) struct SplitHandleFollowWindow {
    window_id: LogicalWindowId,
    originally_resident: bool,
    original_rect: Rect,
}

/// The stand-in follow state of one active Split Handle drag: the dragged
/// cascade's windows and the Slot Profile a cancel restores. Taking the struct
/// on settle leaves no state behind for a later drag or cancel.
#[derive(Debug, Clone)]
pub(in crate::engine_host) struct SplitHandleFollow {
    space: SpaceId,
    previous_profile: SlotProfile,
    windows: Vec<SplitHandleFollowWindow>,
}

impl<D, W, G> EngineHost<D, W, G>
where
    D: EngineDesktop,
    W: WindowWriting,
    G: DiagnosticsReporting,
{
    /// Cover and park the dragged Split's cascade at MouseDown, taking over any
    /// in-flight stand-in timeline from its current frame without landing the
    /// real window. A window already showing a `Resident` proxy skips the
    /// park and keeps its Resident style.
    pub(in crate::engine_host) fn begin_split_handle_follow(&mut self) {
        let Some(space) = self.spaces.current_space() else {
            return;
        };
        let Some(display) = self.target_display() else {
            return;
        };
        let placements = self.split_handle_placements_for(&display);
        let Some(placement) = self
            .split_handle_drag
            .current_placement(&placements)
            .cloned()
        else {
            return;
        };
        let Some(view) = self.spaces.current_view() else {
            return;
        };
        let tree = view.spine_tree();
        let previous_profile = view.slot_profile().clone();
        let Some(cascade_node) = tree.find_node(placement.split_id) else {
            return;
        };
        let layouts = tree.compute_layout(display.visible_frame);
        let mut leaf_frames = BTreeMap::new();
        for (node_id, window_id) in tree.all_leaves() {
            if let Some(frame) = layouts.get(&node_id).copied() {
                leaf_frames.insert(window_id, frame);
            }
        }
        let memory = view.layout_memory();
        let mut windows = Vec::new();
        for (_, window_id) in cascade_node.all_leaves() {
            let Some(fallback) = leaf_frames.get(&window_id).copied() else {
                continue;
            };
            let original_rect = memory.interaction_rect(window_id).unwrap_or(fallback);
            windows.push(SplitHandleFollowWindow {
                window_id,
                originally_resident: memory.has_standin_proxy(window_id),
                original_rect,
            });
        }
        let offscreen_corner = self.spaces.config().offscreen_corner;
        let animated = self.presentation.animated_windows();
        let mut covered = Vec::new();
        for entry in windows {
            let window_id = entry.window_id;
            let in_flight =
                animated.contains(&window_id) || self.has_stand_in_frame_animation(window_id);
            if entry.originally_resident {
                if in_flight {
                    self.forget_stand_in_frame_animation(window_id);
                    self.presentation.abandon(window_id);
                }
                covered.push(entry);
                continue;
            }
            if in_flight {
                // Take the cover over where it currently sits: no present, no
                // park, no landing of the real window mid-gesture.
                self.forget_stand_in_frame_animation(window_id);
                self.presentation.abandon(window_id);
                self.standins.set_mode(window_id, StandInMode::Transition);
                covered.push(entry);
                continue;
            }
            cover_transition(
                window_id,
                entry.original_rect,
                entry.original_rect,
                self.standins.as_mut(),
            );
            if let Some(surface) = self.active_surface(window_id) {
                let park_at = calculate_offscreen_rect(
                    entry.original_rect.size,
                    display.visible_frame,
                    offscreen_corner,
                );
                match self.writer.write(surface, WriteIntent::park(park_at)) {
                    Ok(()) => {
                        self.echo_ledger.arm_pass_writes(
                            Instant::now(),
                            &[(
                                surface,
                                FrameTransition {
                                    from: Some(entry.original_rect),
                                    to: park_at,
                                    kind: TransitionKind::Instant,
                                },
                            )],
                        );
                    }
                    Err(error) => {
                        self.report_error(
                            "split handle drag park write refused",
                            error.to_string(),
                        );
                    }
                }
            }
            covered.push(entry);
        }
        // From the press until the settle, no snapshot worker `ResizeRequest`
        // may park a followed window's real surface: the drag owns its frame,
        // and a pause with no pointer motion is exactly when the worker's
        // own clock asks (split-handle-polish ticket 01).
        self.standins.set_split_handle_follow_suppressed(
            &covered.iter().map(|entry| entry.window_id).collect(),
        );
        self.split_handle_follow = Some(SplitHandleFollow {
            space,
            previous_profile,
            windows: covered,
        });
    }

    /// Present every followed window's stand-in at its current Slot frame.
    /// This is the only write of a drag tick: no real-window write, no EUI.
    pub(in crate::engine_host) fn update_split_handle_follow(&mut self) {
        let Some(follow) = self.split_handle_follow.as_ref() else {
            return;
        };
        let window_ids: Vec<LogicalWindowId> =
            follow.windows.iter().map(|entry| entry.window_id).collect();
        let Some(display) = self.target_display() else {
            return;
        };
        let targets = self.split_handle_follow_targets(display.visible_frame);
        for window_id in window_ids {
            let Some(target) = targets.get(&window_id).copied() else {
                continue;
            };
            // A follow records the frame as the presented rect too, so a
            // snapshot worker `Ready` landing during a pause re-presents the
            // cover where the drag left it, never at the pre-drag rect.
            if !self.standins.follow_stand_in_frame(window_id, target) {
                self.report_error(
                    "split handle drag stand-in frame refused",
                    window_id.0.to_string(),
                );
            }
        }
    }

    /// Settle every followed window on the final Slot geometry: a fitting
    /// target writes one `Unpark` and hides the stand-in (no retire), an
    /// unfitting target switches/keeps the `Resident` proxy. When
    /// `restore_profile` is true the pre-drag Slot Profile returns first.
    fn settle_split_handle_follow(&mut self, restore_profile: bool) {
        let Some(follow) = self.split_handle_follow.take() else {
            return;
        };
        // The release (or cancel) is the one event that restores the real
        // windows; from here the snapshot worker may park them again.
        self.standins
            .set_split_handle_follow_suppressed(&BTreeSet::new());
        if restore_profile {
            self.spaces
                .set_slot_profile(follow.space, follow.previous_profile);
        }
        let Some(display) = self.target_display() else {
            self.report_error(
                "split handle drag settle deferred: no readable display",
                follow.space.0.to_string(),
            );
            return;
        };
        let targets = self.split_handle_follow_targets(display.visible_frame);
        let offscreen_corner = self.spaces.config().offscreen_corner;
        for entry in follow.windows {
            let window_id = entry.window_id;
            let target = targets
                .get(&window_id)
                .copied()
                .unwrap_or(entry.original_rect);
            let limits = self.split_handle_follow_limits(window_id);
            if accommodates(limits, target) {
                let registry =
                    crate::engine_host::writers::registry_writer(&self.writer, &self.identity);
                let landed = self.spaces.land_transition_window(
                    follow.space,
                    window_id,
                    target,
                    &registry,
                    &self.desktop_diagnostics,
                    self.standins.as_mut(),
                    None,
                );
                if landed && let Some(surface) = self.active_surface(window_id) {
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
            } else {
                self.standins.set_mode(window_id, StandInMode::Resident);
                self.standins
                    .present(window_id, target, StandInContent::Snapshot(None));
                let offscreen =
                    calculate_offscreen_rect(target.size, display.visible_frame, offscreen_corner);
                let aspect = if target.size.height > 0.0 {
                    target.size.width / target.size.height
                } else {
                    1.0
                };
                let _ = self.spaces.record_standin_proxy(
                    follow.space,
                    window_id,
                    target,
                    offscreen,
                    aspect,
                    target.size,
                );
            }
        }
        self.standins
            .set_transition_resize_parking_suppressed(&self.presentation.animated_windows());
    }

    fn split_handle_follow_targets(&self, visible_frame: Rect) -> BTreeMap<LogicalWindowId, Rect> {
        let Some(view) = self.spaces.current_view() else {
            return BTreeMap::new();
        };
        let tree = view.spine_tree();
        let layouts = tree.compute_layout(visible_frame);
        let mut targets = BTreeMap::new();
        for (node_id, window_id) in tree.all_leaves() {
            if let Some(frame) = layouts.get(&node_id).copied() {
                targets.insert(window_id, frame);
            }
        }
        targets
    }

    fn split_handle_follow_limits(&self, window_id: LogicalWindowId) -> WindowLimits {
        if let Some(limits) = self
            .spaces
            .current_view()
            .and_then(|view| view.layout_memory().known_limits(window_id))
        {
            return limits;
        }
        let Some(surface) = self.active_surface(window_id) else {
            return WindowLimits::unconstrained();
        };
        self.desktop
            .size_limits(surface)
            .unwrap_or_else(|_| WindowLimits::unconstrained())
    }

    /// The Split Handle release: ends the drag, re-judges the pointer, settles
    /// the followed stand-ins on the final Slot geometry and persists a changed
    /// ratio profile. A release that no longer matches the current placements
    /// takes the cancel path.
    pub(in crate::engine_host) fn end_split_handle_drag(&mut self, point: spool_domain::Point) {
        let placements = self.current_split_handle_placements();
        let valid = self
            .spaces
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
        // The release ends the highlight before the settle pass: the next
        // judgement drops the line back to Hover (pointer on the seam) or Idle.
        self.overlay_pointer_moved(point, Instant::now());
        self.present_backdrop();
        self.set_drag_producer(DragGateProducer::SplitHandle, false);
        self.refresh_pointer_cursor_at(point);
        self.settle_split_handle_follow(false);
        if profile_changed {
            self.persist_slot_profiles();
        }
    }

    /// Every Split Handle cancellation path: restore the pre-drag Slot
    /// Profile, settle the stand-ins back to that layout, reset the reveal
    /// context and re-deliver handles only when a verdict existed.
    pub(in crate::engine_host) fn cancel_split_handle_drag(&mut self) {
        let had_verdict = self.overlay_reveal.dividers_have_state();
        self.split_handle_profile_changed = false;
        self.split_handle_drag.end();
        self.settle_split_handle_follow(true);
        // One reset for both members and the Space binding (Q8): a cancel must
        // never leave a `Dragging`/`Hover` layer behind on either side.
        self.reset_overlay_reveal_context();
        // A cancel must not strand an `Idle` line under a pointer that still
        // rests on the seam: re-judge the pointer that actually is where it is.
        if let Some(space) = self.spaces.current_space() {
            if let Ok(point) = spool_domain::PointerReading::pointer_location(&self.desktop) {
                self.overlay_pointer_moved(point, Instant::now());
            }
            if had_verdict {
                let placements = self.current_split_handle_placements();
                self.present_split_handles_with_divider_state(space, &placements);
            }
        }
        self.present_backdrop();
        self.set_drag_producer(DragGateProducer::SplitHandle, false);
        self.interaction.set_cursor(PointerCursor::Arrow);
    }
}
