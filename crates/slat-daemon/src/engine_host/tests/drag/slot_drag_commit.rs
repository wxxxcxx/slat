//! Slot Drag commits: swaps, outline surfaces and mid-animation retargets.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

/// The Slot Drag MouseUp commit (interaction.rs's swap + interactive layout)
/// direct-writes the swapped windows into their new slots with animation
/// intent: the amended predicate (ADR-0044 §1, item #138) answers 放得下 for
/// both exchange targets — an exchange never parks. The drag phase itself
/// lifts the source as a stand-in follow (`window-drag-redesign` §2.2): that
/// follow parks the source's real window at MouseDown and writes it back at
/// MouseUp, which is the pair of ordinary writes every Slot Drag now costs.
#[test]
fn a_slot_drag_mouseup_swap_animates_the_swapped_windows_into_their_new_slots() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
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
    // Settle the startup layout before observing the drop.
    host.drain_transition_completions();
    // The pre-drop layout: a slot-drag swap exchanges two leaves without
    // changing any slot rectangle, so each window's target is the other's
    // live frame — the owner's exchange, direct-written.
    let pre_drop_frames: BTreeMap<_, _> = desktop_state
        .borrow()
        .windows
        .iter()
        .map(|live| (live.id(), live.frame.unwrap()))
        .collect();
    writer.writes().borrow_mut().clear();
    standins.clear_flight_recordings();

    // The drag phase (down → hover): zero stand-in presentations — the
    // gesture only paints the hover backdrop, no stand-in follows the
    // pointer. The synthetic drag walks the frozen targets only.
    for point in [
        Point::new(500.0, 300.0),
        Point::new(600.0, 350.0),
        Point::new(700.0, 400.0),
    ] {
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point,
        });
    }
    assert!(
        standins.presentations.borrow().is_empty(),
        "the drag phase never presents a stand-in follow"
    );

    // The MouseUp commit: the same engine calls the pointer path makes —
    // swap the chain contents, then the interactive layout. No live facts
    // are read (ADR-0014); the presentation is driven by the diff.
    assert!(
        host.spaces
            .swap_windows(LogicalWindowId(1), LogicalWindowId(3)),
        "the drag's source/target pair is swappable"
    );
    let _report = host
        .apply_interactive_layout()
        .expect("the drop runs one interactive layout");

    // The commit hands the two swapped windows to the engine's frame
    // timeline (ADR-0046): the pass itself writes no target frame, and no
    // park leg, cover or flight runs.
    let commit_writes: Vec<_> = writer.writes().borrow().clone();
    assert_eq!(
        host.active_stand_in_flight_windows(),
        BTreeSet::from([WindowId(1), WindowId(3)]),
        "the swap's two windows animate: {commit_writes:?}"
    );
    assert!(
        commit_writes.iter().any(|write| write.kind.is_park()),
        "changed windows park behind Transition covers: {commit_writes:?}"
    );
    assert!(
        !standins.presentations.borrow().is_empty(),
        "Transition covers present for the swapped windows"
    );
    assert!(
        !host.presentation.is_idle(),
        "the commit starts stand-in flights"
    );

    // The layouts did not change: each window carries into the other's slot.
    let targets = current_layout_targets(&host);
    assert_eq!(targets[&LogicalWindowId(1)], pre_drop_frames[&WindowId(3)]);
    assert_eq!(targets[&LogicalWindowId(3)], pre_drop_frames[&WindowId(1)]);
    // The timeline writes the frames; its last place per window is the slot.
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    for window_id in [WindowId(1), WindowId(3)] {
        let last = landed
            .iter()
            .rev()
            .find(|write| write.window_id == window_id && write.kind.is_place())
            .expect("the timeline wrote the window");
        assert_eq!(
            last.frame,
            Some(targets[&legacy_surface_to_logical(window_id)])
        );
    }
    for window_id in [WindowId(1), WindowId(3)] {
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == window_id)
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(
            live,
            targets[&legacy_surface_to_logical(window_id)],
            "the swap landed at the slot"
        );
    }
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "a successful drop still does not enqueue a settled reconcile"
    );
}

/// A drop onto windows whose flights are already running retargets them:
/// a running park-path flight redirects from the stand-in's current target
/// to the newest layout (one cancel + one animation call each, no new
/// park). The flights are seeded through the real presentation decision —
/// the amended predicate (item #138) routes only limit-violating targets
/// to the park path, so the mid-flight state is staged, not pass-produced.

#[test]
fn a_slot_drag_commit_mid_animation_retargets_the_running_timelines() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let mut standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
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
    host.drain_transition_completions();
    writer.writes().borrow_mut().clear();
    standins.inner.presentations.borrow_mut().clear();

    // Seed one park-path flight per window through the real decision body,
    // toward each window's real layout slot (the state a running animation
    // episode presents to the next pass).
    let mut seeded_targets: BTreeMap<WindowId, Rect> = BTreeMap::new();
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
        seeded_targets.insert(window_id, to);
        seed_stand_in_flight(&mut host, &writer, &mut standins, window_id, from, to);
    }
    let writes_before_commit = writer.writes().borrow().len();

    // The drop lands mid-flight: the same swap + interactive commit. The
    // swapped pair's running flights redirect toward the post-swap slots —
    // the redirect is one cancel + one animation call each, no new park —
    // and the untouched window's flight keeps its target (same target
    // holds, ADR-0044 §3).
    assert!(
        host.spaces
            .swap_windows(LogicalWindowId(1), LogicalWindowId(3)),
        "the drag's source/target pair is swappable"
    );
    let report = host
        .apply_interactive_layout()
        .expect("the drop runs one interactive layout");
    assert_eq!(
        report.writes, 0,
        "the commit defers the real write to the landing"
    );

    // The redirect: two new animation calls (windows 1 and 3 retarget toward
    // the post-swap slots), each preceded by its own cancel; the untouched
    // window's flight is not re-issued (same target holds).
    let post_seed_flights = &standins.flights().clone()[3..];
    assert_eq!(
        post_seed_flights.len(),
        2,
        "two redirected flights, none for the held window: {post_seed_flights:?}"
    );
    // The flight targets after the commit: the redirected pair flies to the
    // post-swap slots; the held window keeps its seeded target (the
    // interactive commit's diff never moved it).
    let targets = current_layout_targets(&host);
    let flight_targets: BTreeMap<_, _> = post_seed_flights
        .iter()
        .map(|(window_id, rect, _)| (*window_id, *rect))
        .collect();
    for (window_id, rect, _) in post_seed_flights {
        assert_eq!(
            rect,
            &targets[&legacy_surface_to_logical(*window_id)],
            "the redirect flies to the newest target"
        );
    }

    // The redirected flights land on the newest targets: one landing per
    // engine boundary (ticket 04), so drain until idle. The tracer's
    // completion mailbox is explicit: the platform callbacks fire for every
    // flying stand-in between boundaries.
    settle_frame_animations(&mut host);
    let mut drains = 0;
    while !host.presentation.is_idle() {
        drains += 1;
        assert!(drains < 20, "drain never converges (iterations: {drains})");
        host.drain_transition_completions();
    }
    let writes = writer.writes().borrow().clone();
    let post_commit = &writes[writes_before_commit..];
    let places: Vec<_> = post_commit
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
    assert_eq!(
        places.len(),
        3,
        "every flying window lands exactly once (two redirects plus the held one): {places:?}"
    );
    for place in &places {
        let expected = if flight_targets.contains_key(&place.window_id) {
            flight_targets[&place.window_id]
        } else {
            // The held window (its seeded flight completed): it lands on the
            // target its own flight carried, the seed's target.
            seeded_targets[&place.window_id]
        };
        assert_eq!(
            place.frame,
            Some(expected),
            "the landing writes the flight's own newest target: {places:?}"
        );
        let live = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == place.window_id)
            .unwrap()
            .frame
            .unwrap();
        assert_eq!(live, place.frame.expect("the placement carries a frame"));
    }
    assert!(
        standins.presented_windows().is_empty(),
        "the covers leave after the landing"
    );
}

#[test]
fn slot_drag_swaps_only_source_and_target_and_commits_once_interactively() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    world
        .borrow_mut()
        .windows
        .extend([scripted_window(3), scripted_window(4), scripted_window(5)]);
    for window_id in [WindowId(3), WindowId(4), WindowId(5)] {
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
    let profile = current_view(&host.spaces).slot_profile().clone();
    host.spaces.add_floating_window(LogicalWindowId(5));
    let floating_before = (
        current_view(&host.spaces).floating_layer().order().to_vec(),
        current_view(&host.spaces)
            .floating_layer()
            .recency()
            .to_vec(),
    );
    host.apply_current_layout();
    let _ = host.scheduler.take_for_tick();

    let display = host.target_display().unwrap();
    let tree_before = current_view(&host.spaces).spine_tree();
    let layouts_before = tree_before.compute_layout(display.visible_frame);
    let leaf_nodes = tree_before.all_leaves();
    let source_node = leaf_nodes
        .iter()
        .find_map(|(node, window)| (*window == LogicalWindowId(1)).then_some(*node))
        .unwrap();
    let target_node = leaf_nodes
        .iter()
        .find_map(|(node, window)| (*window == LogicalWindowId(3)).then_some(*node))
        .unwrap();
    let source_rect = layouts_before[&source_node];
    let target_rect = layouts_before[&target_node];
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let target_center = Point::new(
        target_rect.origin.x + target_rect.size.width / 2.0,
        target_rect.origin.y + target_rect.size.height / 2.0,
    );

    world.borrow_mut().activated.clear();
    world.borrow_mut().raised.clear();
    interaction.events.borrow_mut().clear();
    let regular_writes_before = world.borrow().writes;
    let interactive_writes_before = world.borrow().interactive_writes;
    let reads_before = world.borrow().reads;
    let bounds_reads_before = world.borrow().bounds_reads;
    let live_reads_before = world.borrow().live_read_ids.len();
    let limits_reads_before = world.borrow().limits_reads;

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let reads_after_snapshot = world.borrow().reads;
    let bounds_reads_after_snapshot = world.borrow().bounds_reads;
    assert_eq!(
        bounds_reads_after_snapshot,
        bounds_reads_before + 1,
        "MouseDown snapshots the current display's WindowServer bounds once"
    );
    assert_eq!(
        reads_after_snapshot, reads_before,
        "MouseDown does not need a fresh AX inventory"
    );
    let surfaces = world
        .borrow()
        .backdrop
        .last()
        .cloned()
        .flatten()
        .expect("MouseDown presents the source and candidate target surfaces");
    assert_eq!(
        surfaces
            .iter()
            .filter(|surface| surface.state == BackdropState::DragTarget)
            .count(),
        3
    );
    assert!(
        surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::DragSource
                && surface.key == BackdropSurfaceKey::Window(handle.source_window))
    );
    assert!(
        !surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::DragTargetActive)
    );
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: target_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: target_center,
    });

    // The commit activates the dragged window; the system reports it.
    system_focused(&world, Some(WindowId(1)));
    host.note_focus_event(Some(WindowId(1)));
    let view = current_view(&host.spaces);
    assert_eq!(
        view.window_chain().window_ids(),
        vec![
            LogicalWindowId(3),
            LogicalWindowId(2),
            LogicalWindowId(1),
            LogicalWindowId(4)
        ],
        "only the source and target Slot contents exchange"
    );
    assert_eq!(view.slot_profile(), &profile);
    assert_eq!(
        view.focus_owner(host.focus_event()),
        FocusOwner::Tiling(LogicalWindowId(1))
    );
    assert_eq!(
        (
            view.floating_layer().order().to_vec(),
            view.floating_layer().recency().to_vec(),
        ),
        floating_before,
        "Slot Drag does not change Floating Layer stack or MRU order"
    );
    assert!(world.borrow().activated.is_empty());
    assert!(world.borrow().raised.is_empty());
    // The lift costs exactly one ordinary write — the source's park at
    // MouseDown — and nothing else outside the landing. The landing itself is
    // unchanged from the pre-lift drag: one interactive pass writing the two
    // swapped windows, the lifted source through the drag's write-through.
    assert_eq!(
        world.borrow().writes - regular_writes_before,
        1,
        "the lifted source costs one ordinary write: its park at MouseDown"
    );
    assert_eq!(
        world.borrow().interactive_writes - interactive_writes_before,
        2,
        "one interactive layout writes only the two swapped windows"
    );
    assert_eq!(world.borrow().reads, reads_after_snapshot);
    assert_eq!(
        world.borrow().bounds_reads,
        bounds_reads_after_snapshot,
        "the drag commit reads no more WindowServer bounds"
    );
    assert_eq!(world.borrow().live_read_ids.len(), live_reads_before);
    assert_eq!(world.borrow().limits_reads, limits_reads_before);

    let tree_after = view.spine_tree();
    assert_eq!(
        tree_after.compute_layout(display.visible_frame),
        layouts_before,
        "the swap changes content, not any Slot rectangle"
    );
    assert_eq!(
        tree_after
            .all_leaves()
            .into_iter()
            .map(|(node, _)| node)
            .collect::<Vec<_>>(),
        leaf_nodes.iter().map(|(node, _)| *node).collect::<Vec<_>>(),
        "split direction and node identity remain in place"
    );
    assert_eq!(world.borrow().frames[&WindowId(1)], target_rect);
    assert_eq!(world.borrow().frames[&WindowId(3)], source_rect);
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "successful Slot Drag must not enqueue a settled reconcile"
    );
    assert!(
        presented_drag_state_of(&world, BackdropState::DragTargetActive),
        "the hovered target is painted as the active one"
    );
    assert!(
        !last_backdrop_has_drag_state(&world),
        "MouseUp clears every Slot feedback surface"
    );

    assert!(
        host.write_is_pending(WindowId(1)) && host.write_is_pending(WindowId(3)),
        "interactive layout writes are submitted to the settlement confirmer"
    );
    assert!(
        host.scheduler.take_for_tick().is_none(),
        "interactive layout writes leave no Dirty Mark"
    );
    host.on_window_fact(WindowFactChange::Moved(WindowId(2)));
    assert!(
        host.scheduler
            .take_for_tick()
            .is_some_and(|mark| mark.contains(slat_engine::DirtyReason::WindowMoved)),
        "unrelated geometry facts still dirty the scheduler"
    );
}

#[test]
fn slot_drag_does_not_arm_when_occlusion_inventory_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    install_drag_tree(&mut host);
    host.apply_current_layout();
    let _ = host.scheduler.take_for_tick();

    let chain_before = current_view(&host.spaces).window_chain().window_ids();
    let writes_before = world.borrow().interactive_writes;
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    world.borrow_mut().fail_windows = true;

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(host.slot_drag.is_none());
    assert_eq!(
        current_view(&host.spaces).window_chain().window_ids(),
        chain_before
    );
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
    assert!(diagnostics.0.borrow().iter().any(|event| {
        event.message == "slot drag window inventory unreadable"
            && event
                .fields
                .get("reason")
                .is_some_and(|reason| reason.contains("synthetic window enumeration"))
    }));
    assert_eq!(
        host.request_reconcile(),
        ManualReconcileOutcome::Retrying,
        "the unreadable window inventory also defers the manual reconcile"
    );
}

#[test]
fn invalid_slot_drag_release_has_no_effect_and_reopens_the_gate() {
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

    let view = current_view(&host.spaces);
    let chain_before = view.window_chain().window_ids();
    let profile_before = view.slot_profile().clone();
    let focus_before = view.focus_owner(host.focus_event());
    let frames_before = world.borrow().frames.clone();
    let writes_before = world.borrow().interactive_writes;
    let regular_writes_before = world.borrow().writes;
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let source_center = Point::new(
        handle.slot_rect.origin.x + handle.slot_rect.size.width / 2.0,
        handle.slot_rect.origin.y + handle.slot_rect.size.height / 2.0,
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    host.on_pointer_event(PointerEvent::MouseDragged {
        origin: PointerOrigin::Local,
        point: source_center,
    });
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: source_center,
    });

    let view = current_view(&host.spaces);
    assert_eq!(view.window_chain().window_ids(), chain_before);
    assert_eq!(view.slot_profile(), &profile_before);
    assert_eq!(view.focus_owner(host.focus_event()), focus_before);
    assert_eq!(
        world.borrow().frames,
        frames_before,
        "a release on no target restores the source to its own Slot"
    );
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert_eq!(
        world.borrow().writes - regular_writes_before,
        2,
        "the lifted source is parked at MouseDown and restored at MouseUp; no \
         layout write happens in between"
    );
    assert!(host.scheduler.take_for_tick().is_none());
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("cursor:Arrow")
    );
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
}

#[test]
fn slot_drag_without_a_target_cancels_and_reopens_the_gate() {
    let interaction = RecordingInteraction::default();
    let (mut host, world, _) = host_with_state_components(
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    host.start();
    settle_frame_animations(&mut host);
    let config = current_view(&host.spaces).spine_tree().config;
    let chain = slat_platform_api::legacy::WindowChain::from_entries(vec![
        slat_platform_api::legacy::WindowChainEntry {
            window_id: LogicalWindowId(1),
            first_seen_seq: 0,
        },
    ]);
    let tree = slat_platform_api::legacy::spine_tree(
        &chain,
        &slat_platform_api::legacy::SlotProfile::default(),
        config,
    );
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    host.apply_current_layout();
    let _ = host.scheduler.take_for_tick();

    let chain_before = current_view(&host.spaces).window_chain().window_ids();
    let writes_before = world.borrow().interactive_writes;

    // ADR-0043 §5: the ordinary hover cursor exists only while the handle is
    // revealed. Drive the reveal machine directly — a pointer move into the
    // visible difference, then one advance through the enter delay — instead
    // of through `on_tick`, whose session-window poll would re-adopt the
    // second live window into this test's single-window tree.
    let handle = slot_drag_handle(&host);
    let handle_center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    let hover_at = Instant::now();
    host.overlay_reveal
        .slot_adopt_region(vec![handle.handle_rect], true, hover_at);
    host.overlay_reveal
        .slot_advance(hover_at + slat_platform_api::legacy::SLOT_DRAG_HANDLE_ENTER_DELAY);

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: handle_center,
    });
    let surfaces = last_backdrop_surfaces(&world);
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces[0].state, BackdropState::DragSource);
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: handle_center,
    });

    assert!(host.slot_drag.is_none());
    assert_eq!(
        current_view(&host.spaces).window_chain().window_ids(),
        chain_before
    );
    assert_eq!(world.borrow().interactive_writes, writes_before);
    assert!(host.scheduler.take_for_tick().is_none());
    assert_eq!(
        interaction.events.borrow().last().map(String::as_str),
        Some("cursor:OpenHand"),
        "an invalid release over the revealed Handle restores its hover cursor"
    );
    assert!(!last_backdrop_has_drag_state(&world));
}

#[test]
fn a_screen_covering_source_keeps_its_drag_outline_surface() {
    let (mut host, world, _) = host_with_state();
    host.start();
    settle_frame_animations(&mut host);
    let config = current_view(&host.spaces).spine_tree().config;
    let chain = slat_platform_api::legacy::WindowChain::from_entries(vec![
        slat_platform_api::legacy::WindowChainEntry {
            window_id: LogicalWindowId(1),
            first_seen_seq: 0,
        },
    ]);
    let tree = slat_platform_api::legacy::spine_tree(
        &chain,
        &slat_platform_api::legacy::SlotProfile::default(),
        config,
    );
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current()
            .tiled(tree.root().unwrap().clone())
            .focused_on_window(WindowId(1))
            .without_layout_facts(),
    );
    host.apply_current_layout();
    let _ = host.scheduler.take_for_tick();
    let visible = host.target_display().expect("display").visible_frame;
    world.borrow_mut().latest_window_facts.insert(
        WindowId(1),
        slat_platform_api::legacy::WindowFact {
            frame: Some(visible),
            is_full_screen: true,
        },
    );

    let handle = slot_drag_handle(&host);
    let center = Point::new(
        handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
        handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: center,
    });
    let surfaces = last_backdrop_surfaces(&world);
    assert!(
        surfaces
            .iter()
            .any(|surface| surface.state == BackdropState::DragSource),
        "a covering window must keep its Floating drag outline: {surfaces:?}"
    );
}

/// Both cases are app windows at the Normal layer: a managed float and a
/// window Slat does not manage. Either one covers the target Slot, so the
/// drop is refused. System-level windows (the Space backdrop, the Dock, the
/// menu bar) are a different class and never occlude; see
/// `system_windowserver_windows_never_mask_a_slot_drag_target`.
#[test]
fn slot_drag_rejects_floating_and_ignored_window_occlusion() {
    for (occluder, floating) in [(WindowId(5), true), (WindowId(6), false)] {
        let interaction = RecordingInteraction::default();
        let (mut host, world, _) = host_with_state_components(
            TestStandIns::default().into(),
            Box::new(interaction.clone()),
        );
        world
            .borrow_mut()
            .windows
            .insert(0, scripted_window(occluder.0));
        world
            .borrow_mut()
            .windows
            .extend([scripted_window(3), scripted_window(4)]);
        for window_id in [WindowId(3), WindowId(4), occluder] {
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
        if floating {
            host.spaces
                .add_floating_window(legacy_surface_to_logical(occluder));
        }

        let display = host.target_display().unwrap();
        let tree = current_view(&host.spaces).spine_tree();
        let target_node = tree
            .all_leaves()
            .into_iter()
            .find_map(|(node, window)| (window == LogicalWindowId(3)).then_some(node))
            .unwrap();
        let target_rect = tree.compute_layout(display.visible_frame)[&target_node];
        if let Some(window) = world
            .borrow_mut()
            .windows
            .iter_mut()
            .find(|window| window.id() == occluder)
        {
            window.window.cg_bounds = Some(target_rect);
            window.window.layer = WindowLayer::Normal;
            window.frame = Some(target_rect);
        }
        host.apply_current_layout();
        let _ = host.scheduler.take_for_tick();
        interaction.events.borrow_mut().clear();

        let chain_before = current_view(&host.spaces).window_chain().window_ids();
        let writes_before = world.borrow().interactive_writes;
        let handle = slot_drag_handle(&host);
        let handle_center = Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        );
        let target_center = Point::new(
            target_rect.origin.x + target_rect.size.width / 2.0,
            target_rect.origin.y + target_rect.size.height / 2.0,
        );

        host.on_pointer_event(PointerEvent::MouseDown {
            modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
            origin: PointerOrigin::Local,
            point: handle_center,
        });
        host.on_pointer_event(PointerEvent::MouseDragged {
            origin: PointerOrigin::Local,
            point: target_center,
        });
        host.on_pointer_event(PointerEvent::MouseUp {
            origin: PointerOrigin::Local,
            point: target_center,
        });

        assert_eq!(
            current_view(&host.spaces).window_chain().window_ids(),
            chain_before,
            "occluder {occluder:?} must prevent a Slot swap"
        );
        assert_eq!(world.borrow().interactive_writes, writes_before);
        assert!(!last_backdrop_has_drag_state(&world));
    }
}
