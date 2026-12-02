use super::*;

/// A second swap while the first animation runs redirects every still-moving
/// window from its current progress toward the newest layout (ticket 03):
/// the frames continue from where the stand-in shows them instead of
/// replaying the covered path, the redirected segment runs half the
/// configured duration (spec Q8), and the landing writes only the newest
/// targets (ADR-0032).
#[test]
fn a_swap_during_an_animation_retargets_to_the_latest_layout() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.engine.set_focused_window(Some(WindowId(1)));
    writer.writes().borrow_mut().clear();
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));
    host.drain_transition_completions();
    let presentations_at_retarget = standins.inner.presentations.borrow().len();

    // Swap back: the newest target is the pre-swap layout. The first swap
    // made the focused window the rightmost leaf, so the return trip is Left.
    host.engine.set_focused_window(Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Left)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));

    // Post-retarget container frames: where the redirected timelines end.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    let mut targets = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            targets.insert(window, frame);
        }
    }

    // Half the configured duration (spec Q8): 90ms after the retarget the
    // redirected flight is still running — nothing has landed yet.
    host.drain_transition_completions();
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .all(|write| write.kind != spool_testkit::ScriptedWriteKind::Place),
        "the redirected segment runs half the duration before landing"
    );
    // The covers still show the begin rects: the retarget re-issues the
    // AppKit animation, it does not replay the covered path in Spool.
    let pre_retarget: BTreeMap<_, _> = standins
        .inner
        .presentations
        .borrow()
        .iter()
        .take(presentations_at_retarget)
        .filter(|(window_id, _, _)| targets.contains_key(window_id))
        .map(|(window_id, rect, _)| (*window_id, *rect))
        .collect();
    assert_eq!(pre_retarget.len(), 2);
    // The retarget is one new animation call per window toward the newest
    // target, each preceded by its own explicit cancel (ADR-0044 §2): the
    // flight continues from where AppKit shows it, with no Spool frames.
    let flights = standins.flights().clone();
    let cancels = standins.cancels().clone();
    assert_eq!(flights.len(), 4, "two initial flights plus two retargets");
    assert_eq!(cancels.len(), 4, "every flight cancels its predecessor");
    for (index, (window_id, rect, _)) in flights.iter().enumerate() {
        assert_eq!(cancels.get(index), Some(window_id));
        if index >= 2 {
            assert_eq!(
                rect, &targets[window_id],
                "the retarget flies to the newest target"
            );
        }
    }
    assert_eq!(
        standins.inner.presentations.borrow().len(),
        presentations_at_retarget,
        "the redirect presents nothing new: AppKit owns the motion"
    );

    // The completion callbacks fire between loop boundaries; the engine loop
    // emits the landings serially, one window per call (ADR-0044 §3).
    standins.complete(&[WindowId(1), WindowId(2)]);
    host.drain_transition_completions();
    host.drain_transition_completions();
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Place)
        .collect();
    assert_eq!(places.len(), 2, "only the final landing places: {writes:?}");
    let total_parks = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Park)
        .count();
    assert_eq!(
        total_parks, 4,
        "two begin parks plus two landing resize legs — a re-targeting window          never parks a third time: {writes:?}"
    );
    for place in &places {
        assert_eq!(
            place.frame,
            Some(targets[&place.window_id]),
            "the landing writes the newest target"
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
    assert!(standins.presented_windows().is_empty());
}

/// Ticket 05 (owner Q5): a Manual Reconcile's correction animates exactly
/// like a command's layout. The corrected window's target still fits its
/// slot, so the pass takes the direct-write route (ticket 04, ADR-0044 §1):
/// one system-tween Place at the slot target, no park, no cover, and the
/// tween exemption armed so settled passes don't fight the system tween.
#[test]
fn a_manual_reconcile_animates_the_corrected_window_and_lands_once() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();

    // Drift window 1 away from its slot: exactly what a reconcile corrects.
    let _drifted = {
        let mut state = desktop_state.borrow_mut();
        let live = state
            .windows
            .iter_mut()
            .find(|window| window.id() == WindowId(1))
            .unwrap();
        let slot = live.frame.unwrap();
        // Drift horizontally only: the slot is nearly full height, so a
        // vertical drift would leave the on-screen test's bounds and the
        // reconcile would write instantly instead of animating.
        let moved = Rect::new(
            slot.origin.x + 60.0,
            slot.origin.y,
            slot.size.width,
            slot.size.height,
        );
        live.frame = Some(moved);
        moved
    };
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);

    // Ticket 04: the fitting correction rides the direct-write route — one
    // system-tween Place at the slot target, no park, no cover.
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Place)
        .collect();
    assert_eq!(
        places.len(),
        1,
        "the corrected window writes once with system-tween intent: {writes:?}"
    );
    assert_eq!(places[0].window_id, WindowId(1));
    assert!(
        writes
            .iter()
            .all(|write| write.kind != spool_testkit::ScriptedWriteKind::Park),
        "no park legs on the direct-write route: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "the fitting target never needs a stand-in cover"
    );
    assert_eq!(
        standins
            .transition_resize_parking_suppressed
            .borrow()
            .last()
            .cloned()
            .unwrap(),
        BTreeSet::<WindowId>::new(),
        "no ResizeRequest suppression without a parked window"
    );

    // The slot target the write lands.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    let mut targets = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            targets.insert(window, frame);
        }
    }
    let target = targets[&WindowId(1)];
    assert_eq!(
        places[0].frame,
        Some(target),
        "the write carries the slot target"
    );
    let live = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|live| live.id() == WindowId(1))
        .expect("window 1 survives the reconcile")
        .frame
        .unwrap();
    assert_eq!(
        live, target,
        "the corrected window's live frame is the target"
    );
    assert!(
        host.echo_ledger
            .round_state(WindowId(1))
            .expect("the write armed an echo round")
            .exempt_tween,
        "the animation-intent write arms the tween exemption"
    );
    assert!(
        host.presentation.is_idle(),
        "the direct write needs no presentation state"
    );

    // The write already landed: a follow-up reconcile converges without a
    // second write to the corrected window.
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();
    assert_eq!(host.request_reconcile(), ManualReconcileOutcome::Ran);
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .all(|write| write.window_id != WindowId(1)),
        "reconcile converges without rewriting the corrected window: {:?}",
        writer.writes().borrow()
    );
}

/// An event storm of dirty marks with no geometry change never starts an
/// animation: the engine-loop reconcile's non-animating origins stay instant,
/// and even a storm of display-change marks finds an empty changed set.
#[test]
fn a_no_change_event_storm_presents_nothing() {
    let scenario = scripted_scenario(&[1, 2]);
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();
    standins.presentations.borrow_mut().clear();

    for _ in 0..8 {
        host.on_system_event(spool_domain::SystemEvent::ApplicationActivated(ProcessId(
            0,
        )));
        host.on_tick();
        host.on_system_event(spool_domain::SystemEvent::DisplaysChanged);
        host.on_tick();
    }

    assert!(
        standins.presentations.borrow().is_empty(),
        "a converged desktop produces no animation noise under an event storm: {:?}",
        standins.presentations.borrow()
    );
    assert!(
        standins
            .transition_resize_parking_suppressed
            .borrow()
            .iter()
            .all(BTreeSet::is_empty),
        "no window ever entered the animating set"
    );
}

/// Ticket 05: a display change that reshapes the surviving display reflows its
/// visible Space. Ticket 04: the reflowed window is alone in the changed set,
/// so its target still fits — the pass takes the direct-write route (ADR-0044
/// §1): one system-tween Place at the new slot, no park, no cover.
#[test]
fn a_display_change_animates_the_surviving_displays_reflow() {
    let scenario = scripted_scenario(&[1]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    let old_frame = desktop_state.borrow().windows[0].frame.unwrap();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    // The surviving display grows: its Space must reflow to the new frame.
    {
        let mut state = desktop_state.borrow_mut();
        let display = &mut state.displays[0];
        display.frame = Rect::new(
            display.frame.origin.x,
            display.frame.origin.y,
            display.frame.size.width + 200.0,
            display.frame.size.height,
        );
        display.visible_frame = Rect::new(
            display.visible_frame.origin.x,
            display.visible_frame.origin.y,
            display.visible_frame.size.width + 200.0,
            display.visible_frame.size.height,
        );
    }
    host.on_system_event(spool_domain::SystemEvent::DisplaysChanged);
    host.on_tick();

    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Place)
        .collect();
    assert_eq!(
        places.len(),
        1,
        "the reflow writes once with system-tween intent: {writes:?}"
    );
    assert_eq!(places[0].window_id, WindowId(1));
    assert!(
        writes
            .iter()
            .all(|write| write.kind != spool_testkit::ScriptedWriteKind::Park),
        "no park legs on the direct-write route: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "the fitting reflow never covers"
    );

    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    let target = layouts
        .iter()
        .find_map(|(node_id, frame)| {
            tree.find_node(*node_id)
                .and_then(|node| node.window_id())
                .filter(|window| *window == WindowId(1))
                .map(|_| *frame)
        })
        .expect("the reflowed window has a new slot");

    assert_eq!(places[0].frame, Some(target));
    let live = desktop_state.borrow().windows[0].frame.unwrap();
    assert_eq!(live, target, "the reflow lands the new slot");
    assert!(
        host.echo_ledger
            .round_state(WindowId(1))
            .expect("the write armed an echo round")
            .exempt_tween,
        "the animation-intent write arms the tween exemption"
    );
    assert!(
        host.presentation.is_idle(),
        "the direct write needs no presentation state"
    );
    let _ = old_frame;
}

/// Ticket 02 (ADR-0044 §1): closing a tiled window refills the survivors
/// through the direct-write path — one ordinary write with animation intent
/// lets the system tween carry the survivor into the freed space. No
/// stand-in covers the survivor and nothing parks; the closing window itself
/// is gone before the pass runs, so it never animates.
#[test]
fn a_closed_windows_neighbours_animate_into_the_freed_space() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();

    // The user closes window 1: the fact removes it from the scripted
    // desktop, exactly what a real disappearance leaves behind.
    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(1));
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    // The survivor's new target: the full display, since its neighbour left.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    let target = layouts
        .iter()
        .find_map(|(node_id, frame)| {
            tree.find_node(*node_id)
                .and_then(|node| node.window_id())
                .filter(|window| *window == WindowId(2))
                .map(|_| *frame)
        })
        .expect("the survivor keeps its slot");

    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Place)
        .collect();
    assert_eq!(
        places.len(),
        1,
        "one direct write carries the survivor into the freed space: {writes:?}"
    );
    assert_eq!(places[0].window_id, WindowId(2));
    assert_eq!(places[0].frame, Some(target));
    assert!(
        writes
            .iter()
            .all(|write| write.kind != spool_testkit::ScriptedWriteKind::Park),
        "the refill is the direct-write path: nothing parks"
    );
    assert!(
        standins.presented_windows().is_empty(),
        "no stand-in covers the survivor"
    );
    assert!(
        host.echo_ledger
            .round_state(WindowId(2))
            .expect("the write armed an echo round")
            .exempt_tween,
        "the animation-intent write arms the tween exemption"
    );
}
