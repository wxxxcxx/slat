//! What a Split Handle gesture shows and writes, including the release dual path.

use super::super::*;
use crate::identity_bridge::{legacy_logical_to_surface, legacy_surface_to_logical};
use spool_domain::LogicalWindowId;

#[test]
fn pointer_gestures_outside_the_slot_drag_handle_remain_unowned() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        Box::new(TestStandIns::default()),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4)]);
    for window_id in [WindowId(3), WindowId(4)] {
        world
            .borrow_mut()
            .spaces
            .insert(window_id, vec![SpaceId(7)]);
    }
    host.start();
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    absorb_settled_layout_echoes(&mut host);
    let _ = host.scheduler.take_for_tick();
    interaction.events.borrow_mut().clear();

    let frames_before = world.borrow().frames.clone();
    let reads_before = world.borrow().reads;
    let writes_before = world.borrow().interactive_writes;
    let regular_writes_before = world.borrow().writes;
    let chain_before = current_view(&host.spaces).window_chain().window_ids();
    let profile_before = current_view(&host.spaces).slot_profile().clone();
    let focus_before =
        current_view(&host.spaces).focus_owner(host.focus_event().map(legacy_surface_to_logical));
    let handle = slot_drag_handle(&host);
    let content_point = Point::new(
        handle.slot_rect.origin.x + handle.slot_rect.size.width / 2.0,
        handle.slot_rect.origin.y + handle.slot_rect.size.height / 2.0,
    );
    let titlebar_point = Point::new(
        handle.slot_rect.origin.x + handle.slot_rect.size.width * 0.25,
        handle.slot_rect.origin.y + 10.0,
    );
    // Release over a *different* Slot: a native drag crossing another Slot must
    // not be armed, committed, or cancelled by Slot Drag.
    let target_frame = world.borrow().frames[&WindowId(3)];
    let target_point = Point::new(
        target_frame.origin.x + target_frame.size.width / 2.0,
        target_frame.origin.y + target_frame.size.height / 2.0,
    );
    assert!(!handle.slot_rect.contains(target_point));

    for start in [content_point, titlebar_point] {
        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: start,
        });
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_point,
        });
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_point,
        });
    }

    assert!(host.slot_drag.is_none(), "native drags never own Slot Drag");
    assert!(!host.split_handle_drag.is_active());
    assert_eq!(world.borrow().frames, frames_before);
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert_eq!(
        world.borrow().writes,
        regular_writes_before,
        "native drags crossing another Slot perform no settled layout"
    );
    assert_eq!(
        world.borrow().reads,
        reads_before,
        "native drags outside the Slot Drag Handle never snapshot windows"
    );
    let view = current_view(&host.spaces);
    assert_eq!(view.window_chain().window_ids(), chain_before);
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(
        view.focus_owner(host.focus_event().map(legacy_surface_to_logical)),
        focus_before
    );
    assert!(host.scheduler.take_for_tick().is_none());
    let events = interaction.events.borrow();
    assert!(!events.iter().any(|event| event == "cursor:ClosedHand"));
    assert!(
        !presented_drag_state(&world),
        "native drags never present a backdrop state"
    );
    assert!(
        !events
            .iter()
            .any(|event| event.starts_with("slot-handle:")
                && !event.starts_with("slot-handle-hide:")),
        "native drags never move or replace the Slot Drag Handle: {events:?}"
    );
}

/// Ticket 07 / Q9: a Split Handle drag takes over only its own cascade. A
/// window outside it keeps animating while the gesture runs, and its landing
/// touches no covered window — follow and transition clocks coexist on one
/// Space without geometric interference.
#[test]
fn a_split_handle_drag_leaves_transitions_outside_its_cascade_running() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let mut standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_state_focus(&desktop_state, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();

    // Seed one park-path flight per window through the real decision body
    // (the amended predicate routes only limit-violating targets to the
    // park path): the flying set is what the gesture must leave alone
    // (ADR-0044 §6).
    let mut targets = BTreeMap::new();
    for index in 0..3 {
        let window_id = WindowId(index + 1);
        let from = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame
            .unwrap();
        let to = Rect::new(
            from.origin.x.max(60.0) - 60.0,
            from.origin.y,
            from.size.width,
            from.size.height,
        );
        targets.insert(window_id, to);
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, from, to);
    }
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]),
        "precondition: every seeded flight runs"
    );

    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree().clone();
    let placements = spool_domain::split_handle_placements(&tree, display);
    let handle = placements
        .iter()
        .find(|placement| {
            tree.find_node(placement.split_id)
                .is_some_and(|node| node.all_leaves().len() == 2)
        })
        .expect("the three-window tree has an inner Split handle")
        .clone();
    let cascade: BTreeSet<LogicalWindowId> = tree
        .find_node(handle.split_id)
        .unwrap()
        .all_leaves()
        .into_iter()
        .map(|(_, window_id)| window_id)
        .collect();
    let outside: BTreeSet<LogicalWindowId> = host
        .presentation
        .animated_windows()
        .difference(&cascade)
        .copied()
        .collect();
    assert_eq!(
        cascade,
        BTreeSet::from([LogicalWindowId(2), LogicalWindowId(3)]),
        "precondition: the inner Split's cascade is the two lower windows"
    );
    assert_eq!(
        outside,
        BTreeSet::from([LogicalWindowId(1)]),
        "precondition: the flown outside window is window 1"
    );

    let point = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        host.presentation.animated_windows(),
        BTreeSet::from([LogicalWindowId(1), LogicalWindowId(2), LogicalWindowId(3)]),
        "ADR-0044 §6: the gesture takes nothing over — every flight keeps running"
    );

    let presentations_before_drag = standins.presentations.borrow().len();
    let writes_before_tick = writer.writes().borrow().len();
    // The inner Split is vertical, so the gesture's ratio axis is y.
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: Point::new(point.x, point.y + 10.0),
    });
    assert_eq!(
        &standins.presentations.borrow()[presentations_before_drag..],
        &[][..],
        "a drag tick presents nothing: the follow clock is retired"
    );
    assert_eq!(
        writer.writes().borrow().len(),
        writes_before_tick,
        "a drag tick writes nothing"
    );

    // The flights complete while the gesture is live: the completion
    // mailbox is engine work, not gesture work, so drains inside the drag
    // land them — alone, on their own newest targets, without any write
    // from the gesture itself (two clocks, one Space, no interference).
    // One landing per boundary, so drain until idle.
    while !host.presentation.is_idle() {
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    let landed = &writes[writes_before_tick..];
    let landing_writes: BTreeSet<WindowId> = landed.iter().map(|write| write.window_id).collect();
    assert_eq!(
        landing_writes,
        BTreeSet::from([WindowId(1), WindowId(2), WindowId(3)]),
        "only the flights' own landings wrote: {landed:?}"
    );
    let place = landed
        .iter()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
        .expect("the outside window lands with a placement leg");
    assert_eq!(
        place.frame,
        Some(targets[&WindowId(1)]),
        "the outside window lands on the layout target it was flying toward"
    );
}

#[test]
fn split_handle_gate_still_closes_and_opens_through_producer_counts() {
    // R2 lock: the Split Handle path keeps its gate behavior through the
    // producer refactor.
    let (mut host, _world, _) = native_press_world();
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(7)).unwrap().spine_tree();
    let handle = spool_domain::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose one split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: start,
    });
    assert!(
        !host.scheduler.gates_open(),
        "the Split Handle drag still closes the drag gate"
    );
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: start,
    });
    assert!(
        host.scheduler.gates_open(),
        "the Split Handle release reopens the drag gate"
    );
}

/// The world a release test needs: two managed windows on the scripted
/// display, the root Split handle centre, the settled layout targets,
/// and flight recording so the park path is attributable. `horizontal`
/// reports whether the root Split lays its two leaves side by side
/// (the ratio axis is x) or stacked (the axis is y).
pub(crate) struct ReleaseWorld {
    pub(crate) host: EngineHost<ScriptedDesktop, ScriptedWindowWriter, RecordingDiagnostics>,
    pub(crate) writer: ScriptedWindowWriter,
    pub(crate) desktop: ScriptedDesktop,
    pub(crate) standins:
        super::super::transition::fakes::native_anim_tracer::FlightRecordingStandIns,
    pub(crate) recording: RecordingEngineStandIns,
    pub(crate) diagnostics: RecordingDiagnostics,
    pub(crate) handle_centre: Point,
    pub(crate) horizontal: bool,
}

pub(crate) fn release_world() -> ReleaseWorld {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let diagnostics = scenario.diagnostics.clone();
    let recording = RecordingEngineStandIns::default();
    let standins =
        super::super::transition::fakes::native_anim_tracer::FlightRecordingStandIns::new(
            recording.clone(),
        );
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();

    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree().clone();
    let placement = spool_domain::split_handle_placements(&tree, display)
        .into_iter()
        .find(|placement| {
            tree.find_node(placement.split_id)
                .is_some_and(|node| node.all_leaves().len() == 2)
        })
        .expect("the two-window tree has one root Split handle");
    let horizontal = placement.orientation == spool_domain::SplitOrientation::Horizontal;
    let handle_centre = Point::new(
        placement.handle_rect.origin.x + placement.handle_rect.size.width / 2.0,
        placement.handle_rect.origin.y + placement.handle_rect.size.height / 2.0,
    );
    ReleaseWorld {
        host,
        writer,
        desktop,
        standins,
        recording,
        diagnostics,
        handle_centre,
        horizontal,
    }
}

impl ReleaseWorld {
    /// The point `offset` along the ratio axis from the handle centre.
    pub(crate) fn dragged(&self, offset: f64) -> Point {
        if self.horizontal {
            Point::new(self.handle_centre.x + offset, self.handle_centre.y)
        } else {
            Point::new(self.handle_centre.x, self.handle_centre.y + offset)
        }
    }

    /// MouseDown at the handle centre, then one drag tick by `offset`
    /// along the ratio axis: the gesture is live with the ratio moved.
    pub(crate) fn arm_and_drag(&mut self, offset: f64) {
        self.host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: spool_domain::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: self.handle_centre,
        });
        let point = self.dragged(offset);
        self.host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point,
        });
    }

    pub(crate) fn mouse_up(&mut self, offset: f64) {
        self.host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: self.dragged(offset),
        });
    }

    pub(crate) fn ratio(&self) -> f64 {
        current_view(&self.host.spaces).slot_profile().ratio(0)
    }
}

/// MouseDown arms the gesture without a single write or present; drag
/// ticks keep that invariant while the ratio follows the pointer.
#[test]
fn a_split_handle_drag_takes_no_windows_and_presents_nothing_until_release() {
    let mut world = release_world();
    let baseline_ratio = world.ratio();
    world.arm_and_drag(-40.0);

    assert!(
        world.host.split_handle_drag.is_active(),
        "the gesture armed at MouseDown"
    );
    assert!(
        world.writer.writes().borrow().is_empty(),
        "MouseDown writes nothing: {writes:?}",
        writes = world.writer.writes().borrow()
    );
    assert!(
        world.standins.inner.presentations.borrow().is_empty(),
        "MouseDown presents no cover: the follow clock is retired"
    );
    assert!(
        world.ratio() != baseline_ratio,
        "the drag moved the ratio: {} -> {}",
        baseline_ratio,
        world.ratio()
    );
}

/// The release commit routes each changed leaf through the ADR-0044 §1
/// dual path: under the amended predicate (item #138) every release
/// target holds its leaf's own limits — a slot-drag exchange or ratio
/// change never parks — so both leaves direct-write once with the
/// interactive writer's animation intent, in the same pass, and no
/// stand-in presents (ADR-0044 §1, 2026-12-03 Amendment).
#[test]
fn a_split_handle_release_lands_the_dual_path_once() {
    let mut world = release_world();
    // Shrink the first leaf: the release reflows both leaves into the
    // dragged ratio (both targets hold their limits).
    world.arm_and_drag(-40.0);
    let writes_before_release = world.writer.writes().borrow().len();
    world.mouse_up(-40.0);

    let writes = world.writer.writes().borrow().clone();
    let release_writes = &writes[writes_before_release..];
    assert_eq!(
        world.host.frame_animator.animated_windows().len(),
        2,
        "both leaves animate: {release_writes:?}"
    );
    assert!(
        release_writes.iter().all(|write| !write.kind.is_park()),
        "a fitting release never parks: {release_writes:?}"
    );

    assert_eq!(
        world.recording.presentations.borrow().len(),
        0,
        "no stand-in covers a fitting release"
    );
    assert!(
        world
            .recording
            .transition_resize_parking_suppressed
            .borrow()
            .last()
            .cloned()
            .unwrap()
            .is_empty(),
        "the parking-linkage set stays empty without a parked window"
    );

    let new_targets = current_layout_targets(&world.host);
    settle_frame_animations(&mut world.host);
    let landed = world.writer.writes().borrow().clone();
    for window_id in new_targets.keys().copied() {
        let last = landed.iter().rev().find(|write| {
            write.window_id == legacy_logical_to_surface(window_id) && write.kind.is_place()
        });
        if let Some(last) = last {
            assert_eq!(
                last.frame,
                Some(new_targets[&window_id]),
                "the timeline writes the dragged ratio's layout"
            );
        }
    }
    assert!(
        world.host.presentation.is_idle(),
        "the direct-write release starts no flight"
    );
}

/// ADR-0044 §4: the release's animation-intent write arms the bounded
/// compositor-check exemption. A settled pass inside the system tween (a
/// space-switch tail, a rule reflow) must not judge the compositor's
/// mid-flight frame and rewrite the window — that instant rewrite is the
/// hard jump that cuts the tween the release just started.
#[test]
fn a_release_tween_is_exempt_from_the_following_settled_pass() {
    let mut world = release_world();
    world.arm_and_drag(-40.0);
    world.mouse_up(-40.0);
    let writes_after_release = world.writer.writes().borrow().len();
    let target = current_layout_targets(&world.host)[&LogicalWindowId(1)];
    // The application is mid-tween: the compositor shows neither endpoint.
    let mid_tween = Rect::new(
        target.origin.x - 20.0,
        target.origin.y,
        target.size.width,
        target.size.height,
    );
    world
        .desktop
        .state()
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(1), mid_tween);
    let display = world.host.target_display().expect("a display");
    world
        .host
        .apply_layout_for(&display, spool_domain::PassOrigin::Background);

    assert_eq!(
        world.writer.writes().borrow().len(),
        writes_after_release,
        "the mid-tween compositor frame is exempt, not an instant rewrite: {writes:?}",
        writes = world.writer.writes().borrow()
    );
}

/// A Swap executed while the gesture was live defers its pass to zero
/// writes (diagnosed, never silent) and the MouseUp release lands the
/// swapped tree: under the amended predicate (item #138) both leaves'
/// targets hold their own limits, so the release direct-writes both once
/// with the interactive writer's animation intent — the owner's
/// exchange, no stand-in, no park.
#[test]
fn a_release_landing_a_commanded_swap_direct_writes_both_leaves() {
    let mut world = release_world();
    world.arm_and_drag(-40.0);
    let writes_before_command = world.writer.writes().borrow().len();
    assert!(
        matches!(
            world
                .host
                .execute(EngineCommand::Swap(FocusDirection::Right)),
            EngineCommandResult::Swapped {
                outcome: ContainerSwapOutcome::Swapped { .. }
            }
        ),
        "the command mutates the tree even while the gesture is live"
    );
    assert_eq!(
        world.writer.writes().borrow().len(),
        writes_before_command,
        "the command's layout pass defers: {writes:?}",
        writes = world.writer.writes().borrow()
    );
    assert!(
        world.diagnostics.events().borrow().iter().any(|event| {
            event.message == "layout pass deferred while the split handle drag is live"
        }),
        "the deferral is diagnosed"
    );
    assert!(
        world.recording.presentations.borrow().is_empty(),
        "the deferred pass presents nothing"
    );

    world.mouse_up(-40.0);
    let new_targets = current_layout_targets(&world.host);
    let writes = world.writer.writes().borrow().clone();
    let release_writes = &writes[writes_before_command..];
    assert_eq!(
        world.host.frame_animator.animated_windows().len(),
        2,
        "both swapped leaves animate at the release: {release_writes:?}"
    );
    assert!(
        release_writes.iter().all(|write| !write.kind.is_park()),
        "an exchange never parks: {release_writes:?}"
    );
    assert_eq!(
        world.recording.presentations.borrow().len(),
        0,
        "no cover presents on the direct-write release"
    );
    assert!(
        world
            .recording
            .transition_resize_parking_suppressed
            .borrow()
            .last()
            .cloned()
            .unwrap()
            .is_empty(),
        "the parking-linkage set stays empty"
    );

    settle_frame_animations(&mut world.host);
    let landed = world.writer.writes().borrow().clone();
    for window_id in new_targets.keys().copied() {
        let last = landed.iter().rev().find(|write| {
            write.window_id == legacy_logical_to_surface(window_id) && write.kind.is_place()
        });
        if let Some(last) = last {
            assert_eq!(last.frame, Some(new_targets[&window_id]));
        }
    }
    assert!(
        world.host.presentation.is_idle(),
        "the direct-write release starts no flight"
    );
}

/// Every cancel path — the Space left the visible set, a display change,
/// application termination — ends the gesture with zero real-window
/// writes and zero stand-in presents. ADR-0022 stands: the dragged ratio
/// is not rolled back.
#[test]
fn a_canceled_split_handle_drag_writes_nothing_and_keeps_the_ratio() {
    let mut world = release_world();
    let baseline_ratio = world.ratio();
    world.arm_and_drag(-40.0);
    world
        .host
        .cancel_pointer_interactions_not_visible(&BTreeSet::new());

    assert!(
        world.writer.writes().borrow().is_empty(),
        "the cancel wrote nothing: {writes:?}",
        writes = world.writer.writes().borrow()
    );
    assert!(
        world.standins.inner.presentations.borrow().is_empty(),
        "the cancel presented no stand-in and withdrew none"
    );
    assert!(
        !world.host.split_handle_drag.is_active(),
        "the gesture ended with the cancel"
    );
    let ratio = world.ratio();
    assert!(
        ratio < baseline_ratio,
        "ADR-0022: a cancel does not roll the dragged ratio back:              {baseline_ratio} -> {ratio}"
    );
}

/// A MouseUp without a moved pointer finds no changed window: the
/// release pass writes nothing and the gesture ends cleanly.
#[test]
fn a_zero_delta_split_handle_release_writes_nothing() {
    let mut world = release_world();
    world.host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: spool_domain::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: world.handle_centre,
    });
    world.mouse_up(0.0);
    assert!(
        world.writer.writes().borrow().is_empty(),
        "a zero-delta release writes nothing: {writes:?}",
        writes = world.writer.writes().borrow()
    );
    assert!(world.standins.inner.presentations.borrow().is_empty());
    assert!(
        !world.host.split_handle_drag.is_active(),
        "the gesture ended with the MouseUp"
    );
    assert!(
        world.host.presentation.is_idle(),
        "no animation began for an unchanged layout"
    );
}
