use super::*;

/// Ticket 02 (ADR-0044 §1): the minimized window's own cover stays with the
/// existing convergence (KeepShown), and the survivor refills the freed
/// space through the direct-write path — one animation-intent write, no
/// stand-in over the survivor, nothing parks.
#[test]
fn a_minimized_windows_neighbours_animate_into_the_freed_space() {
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
        !standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, _, _)| *window_id == WindowId(2)),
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
    let writer = scenario.writer.clone();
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
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    let target = layouts
        .iter()
        .find_map(|(node_id, frame)| {
            tree.find_node(*node_id)
                .and_then(|node| node.window_id())
                .filter(|window| *window == WindowId(3))
                .map(|_| *frame)
        })
        .expect("window 3 keeps its slot");

    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Place)
        .collect();
    assert_eq!(
        places.len(),
        1,
        "one direct write carries window 3 into the freed space: {writes:?}"
    );
    assert_eq!(places[0].window_id, WindowId(3));
    assert_eq!(places[0].frame, Some(target));
    assert!(
        writes
            .iter()
            .all(|write| write.kind != spool_testkit::ScriptedWriteKind::Park),
        "the refill is the direct-write path: nothing parks"
    );
    assert!(
        !standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, _, _)| *window_id == WindowId(3)),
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

/// Ticket 02's retarget requirement (ADR-0044 §1): a second window closes
/// while the survivor's first tween is still running, and the fresh pass
/// direct-writes the newest layout with animation intent — the application
/// keeps tweening toward the newest target (retarget semantics are smooth,
/// spike conclusion) and the tween exemption re-arms for the fresh write.
/// A neighbour whose own refill still overlaps present frames keeps the
/// ticket-01 stand-in timeline.
#[test]
fn a_second_closure_mid_animation_retargets_the_running_survivor() {
    let scenario = scripted_scenario(&[1, 2, 3]);
    let writer = scenario.writer.clone();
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

    // First refill: window 2's target is disjoint from every still-present
    // frame, so it direct-writes once; window 3's target overlaps window 2's
    // present frame, so window 3 keeps the park timeline.
    let writes = writer.writes().borrow().clone();
    let places: Vec<_> = writes
        .iter()
        .filter(|write| write.kind == spool_testkit::ScriptedWriteKind::Place)
        .collect();
    assert_eq!(
        places.len(),
        1,
        "the accommodated survivor direct-writes once: {writes:?}"
    );
    assert_eq!(places[0].window_id, WindowId(2));
    assert!(
        !standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, _, _)| *window_id == WindowId(2)),
        "no stand-in covers the direct-written survivor"
    );
    let first_write_frame = places[0].frame;

    // The second closure mid-animation: window 3 also leaves, so the fresh
    // pass direct-writes the newest layout — the running tween retargets.
    desktop_state
        .borrow_mut()
        .windows
        .retain(|live| live.id() != WindowId(3));
    writer.writes().borrow_mut().clear();
    host.on_window_fact(WindowFactChange::Vanished(WindowId(3)));
    host.on_tick();

    // The newest target: window 2 alone, the full display slot.
    let display = host.target_display().unwrap().visible_frame;
    let layouts = current_view(&host.engine)
        .spine_tree()
        .compute_layout(display);
    let tree = current_view(&host.engine).spine_tree();
    let newest_target = layouts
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
    assert_eq!(places.len(), 1, "the fresh pass writes once: {writes:?}");
    assert_eq!(places[0].window_id, WindowId(2));
    assert_ne!(
        places[0].frame, first_write_frame,
        "the fresh write targets the newest layout, not the old one"
    );
    assert_eq!(
        places[0].frame,
        Some(newest_target),
        "the fresh write carries the post-second-closure layout (latest-wins)"
    );
    assert!(
        writes
            .iter()
            .all(|write| write.kind != spool_testkit::ScriptedWriteKind::Park),
        "nothing parks on the survivor's refill"
    );
    assert!(
        !standins
            .presentations
            .borrow()
            .iter()
            .any(|(window_id, _, _)| *window_id == WindowId(2)),
        "the survivor is never covered by a stand-in"
    );
    assert!(
        host.echo_ledger
            .round_state(WindowId(2))
            .expect("the write armed an echo round")
            .exempt_tween,
        "the fresh animation-intent write re-arms the tween exemption"
    );
}

/// Ticket 05: a display change's parked rescue stays instant — the rescue
/// re-anchors the parked real window with a direct placement and never starts
/// a layout timeline for it (the entry matrix's no-animation row).
#[test]
fn a_display_change_rescues_a_parked_window_without_a_layout_timeline() {
    let scenario = scripted_scenario(&[1, 2]);
    let writer = scenario.writer.clone();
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
        host.engine.parks_real_window(WindowId(2)),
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
        writer.writes().borrow().iter().any(|write| {
            write.window_id == WindowId(2) && write.kind == spool_testkit::ScriptedWriteKind::Place
        }),
        "the rescue writes directly, never through a timeline: {:?}",
        writer.writes().borrow()
    );
    assert!(
        standins
            .transition_resize_parking_suppressed
            .borrow()
            .iter()
            .all(|windows| !windows.contains(&WindowId(2))),
        "a parked rescue never joins the animating set"
    );
    assert!(
        standins
            .presentations
            .borrow()
            .iter()
            .all(|(window_id, _, _)| *window_id != WindowId(2)),
        "and gets no transition cover: {:?}",
        standins.presentations.borrow()
    );
}
