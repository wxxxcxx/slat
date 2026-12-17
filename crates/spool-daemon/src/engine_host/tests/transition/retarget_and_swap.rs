//! Mid-flight retargets, swaps and the survivors that reflow around them.

use super::super::*;
use crate::test_support_ids::{legacy_logical_to_surface, legacy_surface_to_logical};
use spool_domain::LogicalWindowId;

/// A second command while a park-path flight runs retargets the running
/// flight from the stand-in's current target toward the newest layout
/// (ticket 03, ADR-0032): the redirect is one new AppKit animation call
/// toward the newest target, each preceded by its own explicit cancel, and
/// the landing writes only the newest targets. The flights are seeded
/// through the real presentation decision — the amended predicate (item
/// #138) routes only limit-violating targets to the park path, so the
/// mid-flight state is staged, not pass-produced.
#[test]
fn a_swap_during_an_animation_retargets_to_the_latest_layout() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let recording = RecordingEngineStandIns::default();
    let mut standins = native_anim_tracer::FlightRecordingStandIns::new(recording.clone());
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    writer.writes().borrow_mut().clear();

    // Seed one flight per window toward the window's real post-swap slot.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let mut slots = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            slots.insert(window, frame);
        }
    }
    for (window_id, slot) in &slots {
        let from = desktop_state
            .borrow()
            .windows
            .iter()
            .find(|live| live.id() == legacy_logical_to_surface(*window_id))
            .unwrap()
            .frame
            .unwrap();
        seed_stand_in_flight(
            &mut host,
            &writer,
            &mut standins,
            legacy_logical_to_surface(*window_id),
            from,
            *slot,
        );
    }
    let presentations_at_retarget = standins.inner.presentations.borrow().len();

    // The retarget: swap the two leaves, so every running flight's newest
    // target is the other window's slot.
    host.note_focus_event(Some(WindowId(1)));
    scripted_focus(&desktop, Some(WindowId(1)));
    assert!(matches!(
        host.execute(EngineCommand::Swap(FocusDirection::Right)),
        EngineCommandResult::Swapped {
            outcome: ContainerSwapOutcome::Swapped { .. }
        }
    ));

    // Post-retarget container frames: where the redirected timelines end.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let mut targets = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            targets.insert(window, frame);
        }
    }

    // The redirect is one new timeline segment per window toward the newest
    // target, restarted in place on the engine's own clock (Item #155).
    let flights = standins.flights().clone();
    assert_eq!(flights.len(), 4, "two seeded flights plus two retargets");
    // A segment whose origin already is the newest target needs no frame and
    // ends at once; every other retarget restarts the timeline in place.
    assert!(
        standins.cancels().len() <= flights.len(),
        "ends never outnumber started segments: {:?} vs {flights:?}",
        standins.cancels()
    );
    for (index, (window_id, rect, _)) in flights.iter().enumerate() {
        if index >= 2 {
            assert_eq!(
                rect,
                &targets[&legacy_surface_to_logical(*window_id)],
                "the retarget flies to the newest target"
            );
        }
    }
    assert_eq!(
        standins.inner.presentations.borrow().len(),
        presentations_at_retarget,
        "the redirect presents nothing new: the engine's tick owns the motion"
    );

    // The engine timeline ends the flight; the loop boundary emits the
    // landings serially, one window per call (ADR-0044 §3).
    settle_frame_animations(&mut host);
    host.drain_transition_completions();
    host.drain_transition_completions();
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind.is_place())
        .collect();
    assert_eq!(places.len(), 2, "only the final landing places: {writes:?}");
    for place in &places {
        assert_eq!(
            place.frame,
            Some(targets[&legacy_surface_to_logical(place.window_id)]),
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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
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
    assert_eq!(
        host.frame_animator.animated_windows(),
        BTreeSet::from([WindowId(1)]),
        "the corrected window runs the frame timeline: {writes:?}"
    );
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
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
        BTreeSet::<LogicalWindowId>::new(),
        "no ResizeRequest suppression without a parked window"
    );

    // The slot target the write lands.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let mut targets = BTreeMap::new();
    for (node_id, frame) in layouts {
        if let Some(window) = tree.find_node(node_id).and_then(|node| node.window_id()) {
            targets.insert(window, frame);
        }
    }
    let target = targets[&LogicalWindowId(1)];
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    let last = landed
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
        .expect("the timeline landed the corrected window");
    assert_eq!(
        last.frame,
        Some(target),
        "the timeline carries the slot target"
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
    let _desktop = scenario.desktop.clone();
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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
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
    assert_eq!(
        host.frame_animator.animated_windows(),
        BTreeSet::from([WindowId(1)]),
        "the reflow runs the frame timeline: {writes:?}"
    );
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
        "no park legs on the direct-write route: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "the fitting reflow never covers"
    );

    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let target = layouts
        .iter()
        .find_map(|(node_id, frame)| {
            tree.find_node(*node_id)
                .and_then(|node| node.window_id())
                .filter(|window| *window == LogicalWindowId(1))
                .map(|_| *frame)
        })
        .expect("the reflowed window has a new slot");

    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    let last = landed
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(1) && write.kind.is_place())
        .expect("the timeline landed the reflowed window");
    assert_eq!(last.frame, Some(target));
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
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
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
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let target = layouts
        .iter()
        .find_map(|(node_id, frame)| {
            tree.find_node(*node_id)
                .and_then(|node| node.window_id())
                .filter(|window| *window == LogicalWindowId(2))
                .map(|_| *frame)
        })
        .expect("the survivor keeps its slot");

    let writes = writer.writes().borrow().clone();
    assert_eq!(
        host.frame_animator.animated_windows(),
        BTreeSet::from([WindowId(2)]),
        "one timeline carries the survivor into the freed space: {writes:?}"
    );
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    let last = landed
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(2) && write.kind.is_place())
        .expect("the timeline landed the survivor");
    assert_eq!(last.frame, Some(target));
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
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

/// Ticket 02 (ADR-0044 §1): the minimized window's own cover stays with the
/// existing convergence (KeepShown), and the survivor refills the freed
/// space through the direct-write path — one animation-intent write, no
/// stand-in over the survivor, nothing parks.
#[test]
fn a_minimized_windows_neighbours_animate_into_the_freed_space() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();

    desktop_state
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == WindowId(1))
        .unwrap()
        .is_minimized = true;
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Minimized(WindowId(1)));
    host.on_tick();

    // The survivor's new target: the full display, since its neighbour left.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let target = layouts
        .iter()
        .find_map(|(node_id, frame)| {
            tree.find_node(*node_id)
                .and_then(|node| node.window_id())
                .filter(|window| *window == LogicalWindowId(2))
                .map(|_| *frame)
        })
        .expect("the survivor keeps its slot");

    let writes = writer.writes().borrow().clone();
    assert_eq!(
        host.frame_animator.animated_windows(),
        BTreeSet::from([WindowId(2)]),
        "one timeline carries the survivor into the freed space: {writes:?}"
    );
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    let last = landed
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(2) && write.kind.is_place())
        .expect("the timeline landed the survivor");
    assert_eq!(last.frame, Some(target));
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
        "the refill is the direct-write path: nothing parks"
    );
    assert!(
        !standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, _, _)| *window_id == LogicalWindowId(2)),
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

/// Ticket 02 (ADR-0044 §1): hiding the owning application (App-level
/// ApplicationHidden) refills the untouched survivor through the
/// direct-write path. Windows 1 and 2 are scripted onto one pid, so hiding
/// takes both of them off-screen; window 3 (its own pid) is untouched and
/// direct-writes into the freed space with animation intent — no cover, no
/// park.
#[test]
fn hiding_an_app_animates_the_surviving_windows_reflow() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();
    // One application owns windows 1 and 2; window 3 belongs to another.
    {
        let mut state = desktop_state.borrow_mut();
        for live in state.windows.iter_mut() {
            live.window.pid = match live.id() {
                WindowId(3) => ProcessId(200),
                _ => ProcessId(101),
            };
        }
    }

    {
        let mut state = desktop_state.borrow_mut();
        for live in state.windows.iter_mut() {
            if live.window.pid == ProcessId(101) {
                live.is_hidden = true;
                live.window.is_on_screen = false;
            }
        }
    }
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    host.on_system_event(SystemEvent::ApplicationHidden);
    host.on_tick();

    // Window 3's new target: the full display, since its neighbours left.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let target = layouts
        .iter()
        .find_map(|(node_id, frame)| {
            tree.find_node(*node_id)
                .and_then(|node| node.window_id())
                .filter(|window| *window == LogicalWindowId(3))
                .map(|_| *frame)
        })
        .expect("window 3 keeps its slot");

    let writes = writer.writes().borrow().clone();
    assert_eq!(
        host.frame_animator.animated_windows(),
        BTreeSet::from([WindowId(3)]),
        "one timeline carries window 3 into the freed space: {writes:?}"
    );
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    let last = landed
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(3) && write.kind.is_place())
        .expect("the timeline landed window 3");
    assert_eq!(last.frame, Some(target));
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
        "the refill is the direct-write path: nothing parks"
    );
    assert!(
        !standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, _, _)| *window_id == LogicalWindowId(3)),
        "no stand-in covers window 3"
    );
    assert!(
        host.echo_ledger
            .round_state(WindowId(3))
            .expect("the write armed an echo round")
            .exempt_tween,
        "the animation-intent write arms the tween exemption"
    );
}

/// Ticket 03's retarget requirement (ADR-0046 §3): a second window closes
/// while the survivor's first frame timeline is still running, and the fresh
/// pass restarts the survivor from its current visual frame toward the newest
/// target — no rewind to the first target's landing. Under the amended
/// predicate both survivors' targets hold their limits, so the first refill
/// direct-writes both (the owner's fitting-refill reading); no stand-in ever
/// covers a survivor.
#[test]
fn a_second_closure_mid_animation_retargets_the_running_survivor() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    let mut host = host_with_scripted_config(
        scenario,
        pinned_transition_mechanism_config(),
        Box::new(standins.clone()),
    );
    host.start();

    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(1));
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();

    host.on_window_fact(WindowFactChange::Vanished(WindowId(1)));
    host.on_tick();

    // First refill: both survivors' targets hold their own limits, so both
    // direct-write once (ADR-0044 §1, 2026-12-03 Amendment).
    let writes = writer.writes().borrow().clone();
    assert_eq!(
        host.frame_animator.animated_windows().len(),
        2,
        "both accommodated survivors animate: {writes:?}"
    );
    assert!(
        writes.iter().all(|write| !write.kind.is_park()),
        "nothing parks on a fitting refill: {writes:?}"
    );
    assert!(
        standins.presentations.borrow().is_empty(),
        "no stand-in covers the direct-written survivors"
    );
    // The second closure mid-animation: window 3 also leaves, so the fresh
    // pass would need a newer target for window 2. Ticket 03 restarts the
    // running timeline from the survivor's current visual frame. The scripted
    // desktop has no WindowServer bounds by default, so this test injects the
    // survivor's on-screen frame for the retarget read.
    let visual = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|live| live.id() == WindowId(2))
        .and_then(|live| live.frame)
        .expect("the survivor has a written frame");
    desktop_state
        .borrow_mut()
        .window_server_frames
        .insert(WindowId(2), visual);
    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(3));
    writer.writes().borrow_mut().clear();
    host.on_window_fact(WindowFactChange::Vanished(WindowId(3)));
    host.on_tick();
    // The readback after the retarget must see the frames the writes produce,
    // not this one-shot visual frame.
    desktop_state
        .borrow_mut()
        .window_server_frames
        .remove(&WindowId(2));

    // The newest target: window 2 alone, the full display slot.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.spaces)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.spaces).spine_tree();
    let newest_target = layouts
        .iter()
        .find_map(|(node_id, frame)| {
            tree.find_node(*node_id)
                .and_then(|node| node.window_id())
                .filter(|window| *window == LogicalWindowId(2))
                .map(|_| *frame)
        })
        .expect("the survivor keeps its slot");
    let writes = writer.writes().borrow().clone();
    assert!(
        !writes
            .iter()
            .any(|write| write.kind.is_place() && write.frame == Some(newest_target)),
        "the guarded pass does not jump to the newest layout: {writes:?}"
    );
    let animation = host
        .frame_animation(WindowId(2))
        .expect("window 2 is still in flight");
    assert_eq!(
        animation.origin_frame(),
        visual,
        "the newest layout retargets from the current visual frame"
    );
    assert_eq!(
        animation.target_frame(),
        newest_target,
        "the newest layout wins the target"
    );
    assert_eq!(
        animation.queued_target(),
        None,
        "a readable visual frame applies the retarget at once"
    );
    assert!(
        !standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, _, _)| *window_id == LogicalWindowId(2)),
        "the survivor is never covered by a stand-in"
    );
    settle_frame_animations(&mut host);
    let landed = writer.writes().borrow().clone();
    let last = landed
        .iter()
        .rev()
        .find(|write| write.window_id == WindowId(2) && write.kind.is_place())
        .expect("the retargeted segment lands window 2");
    assert_eq!(
        last.frame,
        Some(newest_target),
        "latest-wins: the timeline ends on the post-second-closure layout"
    );
}

/// Ticket 05: a display change's parked rescue stays instant — the rescue
/// re-anchors the parked real window with a direct placement and never starts
/// a layout timeline for it (the entry matrix's no-animation row).
#[test]
fn a_display_change_rescues_a_parked_window_without_a_layout_timeline() {
    let scenario = scripted_scenario(&[1, 2]);
    let _desktop = scenario.desktop.clone();
    let writer = scenario.writer.clone();
    let _desktop = scenario.desktop.clone();
    let desktop_state = scenario.desktop.state();
    let standins = RecordingEngineStandIns::default();
    {
        let mut state = desktop_state.borrow_mut();
        state.displays = vec![
            DisplayInfo {
                id: DisplayId("main".into()),
                frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
                visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
                menu_bar_height: 25.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(1),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(1)),
                name: "Main".into(),
                is_active: true,
            },
            DisplayInfo {
                id: DisplayId("second".into()),
                frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
                visible_frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
                menu_bar_height: 0.0,
                spaces: Some(vec![SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                }]),
                current_space: Some(SpaceId(9)),
                name: "Second".into(),
                is_active: false,
            },
        ];
        state.current_space = SpaceId(1);
        state.window_spaces.insert(WindowId(1), vec![SpaceId(1)]);
        state.window_spaces.insert(WindowId(2), vec![SpaceId(9)]);
        // Too large for the secondary display's slot: it parks as a proxy.
        state.limits.insert(
            WindowId(2),
            WindowLimits {
                min_width: Some(2_000.0),
                min_height: Some(1_200.0),
                ..WindowLimits::unconstrained()
            },
        );
    }
    let mut host = host_with_scripted_config(
        scenario,
        LayoutConfig::default(),
        Box::new(standins.clone()),
    );
    host.start();
    assert!(
        host.spaces.parks_real_window(LogicalWindowId(2)),
        "the oversized window starts parked"
    );
    let parked_before = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .frame
        .unwrap();
    writer.writes().borrow_mut().clear();
    standins.presentations.borrow_mut().clear();
    standins
        .transition_resize_parking_suppressed
        .borrow_mut()
        .clear();

    // Unplug the secondary display: the rescue must re-anchor the parked frame.
    desktop_state.borrow_mut().displays.remove(1);
    host.on_system_event(spool_domain::SystemEvent::DisplaysChanged);
    host.on_tick();

    let rescued = desktop_state
        .borrow()
        .windows
        .iter()
        .find(|window| window.id() == WindowId(2))
        .unwrap()
        .frame
        .unwrap();
    assert_ne!(
        rescued, parked_before,
        "the rescue re-anchored the park frame"
    );
    assert!(
        writer
            .writes()
            .borrow()
            .iter()
            .any(|write| { write.window_id == WindowId(2) && write.kind.is_place() }),
        "the rescue writes directly, never through a timeline: {:?}",
        writer.writes().borrow()
    );
    assert!(
        standins
            .transition_resize_parking_suppressed
            .borrow()
            .iter()
            .all(|windows| !windows.contains(&LogicalWindowId(2))),
        "a parked rescue never joins the animating set"
    );
    assert!(
        standins
            .presentations
            .borrow()
            .iter()
            .all(|(window_id, _, _)| *window_id != LogicalWindowId(2)),
        "and gets no transition cover: {:?}",
        standins.presentations.borrow()
    );
}
