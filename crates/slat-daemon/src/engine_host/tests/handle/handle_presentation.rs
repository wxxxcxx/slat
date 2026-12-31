//! What a Split Handle gesture shows and writes, including the release dual path.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn pointer_gestures_outside_the_slot_drag_handle_remain_unowned() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        TestStandIns::default().into(),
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
    settle_frame_animations(&mut host);
    let _ = install_slot_drag_tree(
        &mut host,
        &[WindowId(1), WindowId(2), WindowId(3), WindowId(4)],
    );
    host.apply_current_layout();
    let _ = host.scheduler.take_for_tick();
    interaction.events.borrow_mut().clear();

    let frames_before = world.borrow().frames.clone();
    let reads_before = world.borrow().reads;
    let writes_before = world.borrow().interactive_writes;
    let regular_writes_before = world.borrow().writes;
    let chain_before = current_view(&host.spaces).window_chain().window_ids();
    let profile_before = current_view(&host.spaces).slot_profile().clone();
    let focus_before = current_view(&host.spaces).focus_owner(host.focus_event());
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
            modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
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
    assert_eq!(view.focus_owner(host.focus_event()), focus_before);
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

/// The gesture takes over only its own cascade: a window outside it keeps
/// its stand-in flight running, while the cascade windows switch to the
/// gesture-owned follow and land on MouseUp without any mid-drag Unpark.
#[test]
fn a_split_handle_drag_leaves_transitions_outside_its_cascade_running() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let mut standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    host.note_focus_event(Some(WindowId(1)));
    scripted_state_focus(&desktop_state, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();

    // Seed one park-path flight per window through the real decision body.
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
    let placements = slat_platform_api::legacy::split_handle_placements(&tree, display);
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
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        host.presentation.animated_windows(),
        outside,
        "the gesture takes over only its cascade; the outside flight keeps running"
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
        "a drag tick presents nothing: it only writes stand-in frames"
    );
    assert_eq!(
        writer.writes().borrow().len(),
        writes_before_tick,
        "a drag tick writes no real window"
    );
    assert!(
        standins
            .stand_in_frames
            .borrow()
            .iter()
            .any(|(id, _)| *id == LogicalWindowId(2)),
        "the cascade stand-ins follow the drag"
    );

    // The outside flight keeps its native timeline and finishes after the
    // gesture releases; the gesture itself lands only the cascade.
    let drag_point = Point::new(point.x, point.y + 10.0);
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: drag_point,
    });
    settle_frame_animations(&mut host);
    while !host.presentation.is_idle() {
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    let landed = &writes[writes_before_tick..];
    let place = landed
        .iter()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
        .expect("the outside window lands with a placement leg");
    assert_eq!(
        place.frame,
        Some(targets[&WindowId(1)]),
        "the outside window lands on the layout target it was flying toward"
    );
    assert!(
        landed
            .iter()
            .any(|write| write.window_id == WindowId(2) && write.kind.is_unpark()),
        "the cascade releases through Unpark: {landed:?}"
    );
}

#[test]
fn split_handle_gate_still_closes_and_opens_through_producer_counts() {
    // R2 lock: the Split Handle path keeps its gate behavior through the
    // producer refactor.
    let (mut host, _world, _) = native_press_world();
    let visible = host.target_display().unwrap().visible_frame;
    let tree = host.spaces.view(SpaceId(7)).unwrap().spine_tree();
    let handle = slat_platform_api::legacy::split_handle_placements(&tree, visible)
        .into_iter()
        .next()
        .expect("two windows expose one split handle");
    let start = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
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
        standins.clone().into(),
    );
    host.start();
    settle_frame_animations(&mut host);
    standins.clear_flight_recordings();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    let _ = host.scheduler.take_for_tick();
    writer.writes().borrow_mut().clear();

    let display = host.target_display().unwrap().visible_frame;
    let tree = current_view(&host.spaces).spine_tree().clone();
    let placement = slat_platform_api::legacy::split_handle_placements(&tree, display)
        .into_iter()
        .find(|placement| {
            tree.find_node(placement.split_id)
                .is_some_and(|node| node.all_leaves().len() == 2)
        })
        .expect("the two-window tree has one root Split handle");
    let horizontal =
        placement.orientation == slat_platform_api::legacy::SplitOrientation::Horizontal;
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
            modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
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

/// MouseDown covers the dragged cascade with Transition stand-ins and parks
/// the real windows offscreen; each drag tick writes only the stand-in frame,
/// with zero real-window writes.
#[test]
fn a_split_handle_drag_covers_and_parks_then_follows_with_stand_in_frames() {
    let mut world = release_world();
    let baseline_ratio = world.ratio();
    world.host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: world.handle_centre,
    });
    assert!(
        world.host.split_handle_drag.is_active(),
        "the gesture armed at MouseDown"
    );
    let begin_writes = world.writer.writes().borrow().clone();
    assert_eq!(begin_writes.len(), 2, "both cascade windows park once");
    assert!(
        begin_writes.iter().all(|write| write.kind.is_park()),
        "MouseDown writes only Park: {begin_writes:?}"
    );
    assert_eq!(
        world.recording.presentations.borrow().len(),
        2,
        "both cascade windows present a Transition cover"
    );
    assert!(
        world
            .recording
            .modes
            .borrow()
            .iter()
            .all(|(_, mode)| *mode == slat_platform_api::legacy::StandInMode::Transition),
        "covers start in Transition style"
    );

    world.host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: world.dragged(-40.0),
    });
    assert_eq!(
        world.writer.writes().borrow().len(),
        2,
        "a drag tick writes no real window"
    );
    assert_eq!(
        world.recording.stand_in_frames.borrow().len(),
        2,
        "each cascade window receives one stand-in frame per tick"
    );
    assert!(
        world.ratio() != baseline_ratio,
        "the drag moved the ratio: {} -> {}",
        baseline_ratio,
        world.ratio()
    );
}

/// The release settles each covered window once: a fitting target writes one
/// `Unpark` onto the dragged geometry and hides the stand-in (no retire).
#[test]
fn a_split_handle_release_unparks_each_fitting_stand_in_once() {
    let mut world = release_world();
    world.arm_and_drag(-40.0);
    let writes_before_release = world.writer.writes().borrow().len();
    world.mouse_up(-40.0);

    let writes = world.writer.writes().borrow().clone();
    let release_writes = &writes[writes_before_release..];
    assert_eq!(
        release_writes.len(),
        2,
        "one Unpark per covered window: {release_writes:?}"
    );
    assert!(
        release_writes.iter().all(|write| write.kind.is_unpark()),
        "the release writes only Unpark: {release_writes:?}"
    );
    let new_targets = current_layout_targets(&world.host);
    for write in release_writes {
        let logical = crate::test_support_ids::legacy_surface_to_logical(write.window_id);
        assert_eq!(
            write.frame,
            Some(new_targets[&logical]),
            "each Unpark lands on the dragged layout target"
        );
    }
    assert!(
        world.standins.inner.presented_windows().is_empty(),
        "the landed stand-ins hide"
    );
    assert!(
        world
            .recording
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("retire:")),
        "the release hides only, never retires: {:?}",
        world.recording.events.borrow()
    );
    assert!(
        world.host.active_stand_in_flight_windows().is_empty(),
        "the release lands directly without starting a new timeline"
    );
    assert!(world.host.presentation.is_idle());
}

/// The release writes an instant `Unpark` with no application tween, so a
/// following settled pass converges a real window that drifted off its slot.
#[test]
fn a_settled_pass_after_release_converges_a_drifted_window() {
    let mut world = release_world();
    world.arm_and_drag(-40.0);
    world.mouse_up(-40.0);
    let writes_after_release = world.writer.writes().borrow().len();
    let target = current_layout_targets(&world.host)[&LogicalWindowId(1)];
    let drifted = Rect::new(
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
        .insert(WindowId(1), drifted);
    let display = world.host.target_display().expect("a display");
    world
        .host
        .apply_layout_for(&display, slat_platform_api::legacy::PassOrigin::Background);

    let writes = world.writer.writes().borrow().clone();
    assert_eq!(
        writes.len(),
        writes_after_release + 1,
        "the settled pass corrects the drifted window: {writes:?}"
    );
    let correction = writes.last().unwrap();
    assert_eq!(correction.window_id, WindowId(1));
    assert!(correction.kind.is_place());
    assert_eq!(correction.frame, Some(target));
}

/// A Swap executed while the gesture was live defers its pass to zero writes
/// (diagnosed, never silent), and the MouseUp release settles both covered
/// windows onto the swapped layout through Unpark.
#[test]
fn a_release_landing_a_commanded_swap_unparks_both_leaves() {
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

    world.mouse_up(-40.0);
    let new_targets = current_layout_targets(&world.host);
    let writes = world.writer.writes().borrow().clone();
    let release_writes = &writes[writes_before_command..];
    assert_eq!(
        release_writes.len(),
        2,
        "one Unpark per swapped leaf: {release_writes:?}"
    );
    assert!(
        release_writes.iter().all(|write| write.kind.is_unpark()),
        "the release writes only Unpark: {release_writes:?}"
    );
    for window_id in new_targets.keys().copied() {
        let last = release_writes
            .iter()
            .find(|write| {
                write.window_id == crate::test_support_ids::legacy_logical_to_surface(window_id)
            })
            .expect("each leaf lands once");
        assert_eq!(last.frame, Some(new_targets[&window_id]));
    }
    assert!(
        world.standins.inner.presented_windows().is_empty(),
        "the landed stand-ins hide"
    );
    assert!(world.host.presentation.is_idle());
}

/// Every cancel path restores the pre-drag Slot Profile and settles the
/// covered windows back to that layout with no stranded parked window.
#[test]
fn a_canceled_split_handle_drag_restores_the_layout_and_withdraws_standins() {
    let mut world = release_world();
    let baseline_ratio = world.ratio();
    let baseline_targets = current_layout_targets(&world.host);
    world.arm_and_drag(-40.0);
    let writes_before_cancel = world.writer.writes().borrow().len();
    world
        .host
        .cancel_pointer_interactions_not_visible(&BTreeSet::new());

    let writes = world.writer.writes().borrow().clone();
    let cancel_writes = &writes[writes_before_cancel..];
    assert_eq!(
        cancel_writes.len(),
        2,
        "one Unpark per covered window: {cancel_writes:?}"
    );
    assert!(
        cancel_writes.iter().all(|write| write.kind.is_unpark()),
        "the cancel restores parked windows with Unpark: {cancel_writes:?}"
    );
    for write in cancel_writes {
        let logical = crate::test_support_ids::legacy_surface_to_logical(write.window_id);
        assert_eq!(
            write.frame,
            Some(baseline_targets[&logical]),
            "the cancel restores the pre-drag slot geometry"
        );
    }
    assert!(
        world.standins.inner.presented_windows().is_empty(),
        "the cancel withdraws every stand-in"
    );
    assert!(
        world
            .recording
            .events
            .borrow()
            .iter()
            .all(|event| !event.starts_with("retire:")),
        "the cancel hides only, never retires: {:?}",
        world.recording.events.borrow()
    );
    assert!(
        !world.host.split_handle_drag.is_active(),
        "the gesture ended with the cancel"
    );
    let ratio = world.ratio();
    assert!(
        (ratio - baseline_ratio).abs() < 1e-12,
        "a cancel restores the pre-drag ratio: {baseline_ratio} -> {ratio}"
    );
}

/// A MouseUp without a moved pointer returns both covered windows to their
/// original slots through Unpark and withdraws the stand-ins.
#[test]
fn a_zero_delta_split_handle_release_returns_each_window_to_its_slot() {
    let mut world = release_world();
    let baseline_targets = current_layout_targets(&world.host);
    world.host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: world.handle_centre,
    });
    world.mouse_up(0.0);
    let writes = world.writer.writes().borrow().clone();
    assert_eq!(
        writes.len(),
        4,
        "two parks at MouseDown and two Unparks at release: {writes:?}"
    );
    let release_writes = &writes[2..];
    assert!(
        release_writes.iter().all(|write| write.kind.is_unpark()),
        "the release returns both windows through Unpark: {release_writes:?}"
    );
    for write in release_writes {
        let logical = crate::test_support_ids::legacy_surface_to_logical(write.window_id);
        assert_eq!(write.frame, Some(baseline_targets[&logical]));
    }
    assert!(world.standins.inner.presented_windows().is_empty());
    assert!(
        !world.host.split_handle_drag.is_active(),
        "the gesture ended with the MouseUp"
    );
    assert!(
        world.host.presentation.is_idle(),
        "no animation began for an unchanged layout"
    );
}
