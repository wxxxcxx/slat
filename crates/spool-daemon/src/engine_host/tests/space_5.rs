use super::*;

#[test]
fn tree_payload_exposes_namespaced_container_ids_and_structure() {
    let (mut host, _, _) = host_with_state();
    host.start();
    let payload = host.tree_payload();
    let space = &payload["spaces"][0];
    assert_eq!(space["spaceId"], "7");
    let root = &space["tree"];
    assert!(
        root["containerId"]
            .as_str()
            .is_some_and(|id| id.starts_with("t:"))
    );
    assert!(root.get("children").is_some());
}

/// Two displays show a Space each while a third, active display reports no
/// current Space. That is the half-read SkyLight case: the pass can still
/// traverse both Visible Spaces, but the active display cannot name the Space
/// to restore afterwards.
pub(crate) fn displays_with_an_active_display_reporting_no_current_space(
    left: SpaceId,
    right: SpaceId,
) -> Vec<DisplayInfo> {
    let mut displays = side_by_side_displays(left, right);
    displays[0].is_active = false;
    displays.push(DisplayInfo {
        id: DisplayId("active".into()),
        frame: Rect::new(2200.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(2200.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "Active".into(),
        is_active: true,
    });
    displays
}

#[test]
fn tree_payload_marks_only_the_active_floating_container_when_focus_leaves_the_tree() {
    let (mut host, _, _) = host_with_state();
    host.start();
    host.engine.add_floating_window(WindowId(77));
    host.engine.focus_floating_window(WindowId(77));

    let payload = host.tree_payload();
    let mut focused_tree_containers = Vec::new();
    fn collect_focused(node: &serde_json::Value, found: &mut Vec<String>) {
        if node["focused"].as_bool() == Some(true) {
            found.push(node["containerId"].as_str().unwrap_or("?").into());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            collect_focused(child, found);
        }
    }
    collect_focused(&payload["spaces"][0]["tree"], &mut focused_tree_containers);

    assert!(focused_tree_containers.is_empty());
    assert_eq!(
        payload["spaces"][0]["floating"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|container| container["focused"] == true)
            .count(),
        1
    );
}

#[test]
fn relative_space_switch_steps_onto_a_fullscreen_neighbour() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![
            SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            },
            SpaceInfo {
                id: SpaceId(456),
                kind: SpaceType::FullscreenApp,
            },
        ]),
        current_space: Some(SpaceId(7)),
        name: "Main".into(),
        is_active: true,
    }];
    host.start();

    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(456)));
    assert_eq!(
        world.borrow().space_switch_requests,
        vec![(SpaceId(456), DisplayId("main".into()))],
        "a fullscreen Space is a real step, not a skipped entry"
    );
}

#[test]
fn focus_display_empty_target_warps_pointer_and_persists_for_relative_space_switch() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = vec![
        DisplayInfo {
            id: DisplayId("left".into()),
            frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
            visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![SpaceInfo {
                id: SpaceId(7),
                kind: SpaceType::UserDesktop,
            }]),
            current_space: Some(SpaceId(7)),
            name: "Left".into(),
            is_active: true,
        },
        DisplayInfo {
            id: DisplayId("right".into()),
            frame: Rect::new(1000.0, 0.0, 1200.0, 900.0),
            visible_frame: Rect::new(1000.0, 25.0, 1200.0, 850.0),
            menu_bar_height: 25.0,
            spaces: Some(vec![
                SpaceInfo {
                    id: SpaceId(8),
                    kind: SpaceType::UserDesktop,
                },
                SpaceInfo {
                    id: SpaceId(9),
                    kind: SpaceType::UserDesktop,
                },
            ]),
            current_space: Some(SpaceId(8)),
            name: "Right".into(),
            is_active: false,
        },
    ];
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    let activated_before_focus = world.borrow().activated.clone();

    assert_eq!(
        host.focus_display_target(spool_domain::DisplayTarget::Direction(
            FocusDirection::Right,
        )),
        DisplayFocusOutcome::Focused
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(8)));
    assert_eq!(host.engine.focus_owner(), FocusOwner::None);
    assert_eq!(world.borrow().focused_window, Some(WindowId(1)));
    assert_eq!(world.borrow().activated, activated_before_focus);
    assert_eq!(world.borrow().pointer, Point::new(1600.0, 450.0));

    let _ = host.request_reconcile();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Switched
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(9)));
    assert_eq!(world.borrow().displays[1].current_space, Some(SpaceId(9)));

    world.borrow_mut().pointer = Point::new(500.0, 400.0);
    let _ = host.request_reconcile();
    assert_eq!(
        host.switch_space_target(spool_domain::SpaceTarget::Step(
            spool_domain::SpaceStep::Next
        )),
        SpaceSwitchCommandOutcome::Noop
    );
    assert_eq!(host.engine.current_space(), Some(SpaceId(7)));
}

/// §4.2 says "insert after the target focus". The generic tiling-insert path
/// first honours a *departure slot*: a window that has left this Known Space
/// before returns to the slot it departed from. That is the established
/// chain/restore contract (the same rule that returns a window from the
/// Floating Layer to its old slot), so a second move into the same Space
/// restores the earlier position instead of re-inserting after the current
/// focus. This test pins that observable behaviour so the two rules cannot
/// silently disagree: the first insertion follows the focus, a later
/// re-entry restores its departure slot even when the focus moved.
#[test]
fn a_second_display_move_into_the_same_space_restores_the_departure_slot() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.start();
    host.engine.ensure_space(SpaceId(8));
    for id in [WindowId(3), WindowId(4), WindowId(5)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
        assert!(host.engine.insert_into_initialized_space(
            SpaceId(8),
            id,
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
        ));
    }
    host.engine.switch_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(3)));
    host.engine.switch_space(SpaceId(7));
    host.engine.set_focused_window(Some(WindowId(1)));

    // First entry: after the target focus (3), i.e. index 1.
    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(1), WindowId(4), WindowId(5)]
    );

    // Move back left, which records departure slot 1 in Space 8. The moving
    // window now lives in Space 8, so the engine has to be on Space 8 with it
    // focused for the command to find it.
    host.engine.switch_space(SpaceId(8));
    assert!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&WindowId(1)),
        "the moved window is a member of Space 8's chain"
    );
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Id(DisplayId("left".into())),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(4), WindowId(5)],
        "the source Space keeps its remaining chain"
    );

    // Re-enter with the target Space's focus now on 5. The departure-slot
    // restore wins over "insert after the current focus", because the generic
    // insert path owns that rule for every return to a Known Space.
    host.engine.switch_space(SpaceId(8));
    host.engine.set_focused_window(Some(WindowId(5)));
    host.engine.switch_space(SpaceId(7));
    host.engine.set_focused_window(Some(WindowId(1)));
    assert_eq!(
        host.engine.focused_window_id(),
        Some(WindowId(1)),
        "the engine is on the source Space with the moving window focused"
    );
    assert_eq!(
        host.move_focused_container_to_display(
            spool_domain::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        spool_domain::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.engine
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![WindowId(3), WindowId(1), WindowId(4), WindowId(5)],
        "a re-entry restores the recorded departure slot, not the new focus"
    );
}

#[test]
fn a_misplaced_standin_is_dismissed_and_rebuilt_once_in_its_expected_space() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());

    host.start();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the proxied window starts out covered"
    );
    let screenshot = WindowScreenshot {
        data: vec![7],
        pixel_width: 10,
        pixel_height: 5,
    };
    standins.content.borrow_mut().insert(
        WindowId(1),
        StandInContent::Snapshot(Some(screenshot.clone())),
    );
    let target = *standins
        .targets
        .borrow()
        .get(&WindowId(1))
        .expect("the proxy registered a snapshot target");
    let writes_before = world.borrow().writes;
    let live_reads_before = world.borrow().live_read_ids.len();

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "dismiss:1", "present:1"],
        "the misplaced stand-in is destroyed and presented again exactly once"
    );
    let presentations = standins.presentations.borrow();
    let original_rect = presentations[0].1;
    let (rebuilt_window, rebuilt_rect, rebuilt_content) =
        presentations.last().expect("a rebuild present");
    assert_eq!(*rebuilt_window, WindowId(1));
    assert_eq!(
        *rebuilt_rect, original_rect,
        "the rebuild reuses the layout rect Spool already remembers instead of a live frame"
    );
    assert_eq!(
        *rebuilt_content,
        StandInContent::Snapshot(Some(screenshot)),
        "the rebuild reuses the screenshot captured before dismiss cleared the cache"
    );
    assert_eq!(
        standins.registered.borrow().last(),
        Some(&(WindowId(1), target)),
        "the rebuild re-registers the target of the unchanged layout projection"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "rebuilding a stand-in never writes a real window"
    );
    assert!(
        !world.borrow().live_read_ids[live_reads_before..]
            .contains(&standin_window_number(WindowId(1))),
        "rebuilding a stand-in never reads the real window's live frame"
    );
    assert!(
        standins.frame_reads.borrow().is_empty(),
        "the rebuild path does not need the stand-in's own frame"
    );

    assert_eq!(
        diagnostics.category(),
        spool_domain::DiagnosticCategory::StandinSpace,
        "stand-in Space events must use the presentation host's own reporter"
    );
    let notices = standin_space_events(&diagnostics);
    assert_eq!(notices.len(), 3, "{notices:?}");
    assert!(
        notices
            .iter()
            .all(|event| event.level == spool_domain::DiagnosticLevel::Notice)
    );
    let mismatch = &notices[0];
    assert_eq!(mismatch.fields.get("window").map(String::as_str), Some("1"));
    assert_eq!(
        mismatch.fields.get("expectedSpace").map(String::as_str),
        Some("7")
    );
    assert_eq!(
        mismatch.fields.get("actualSpaces").map(String::as_str),
        Some("8")
    );
    assert_eq!(
        mismatch.fields.get("standinWindow").map(String::as_str),
        Some("1001")
    );
    assert_eq!(
        mismatch.fields.get("rebuildCount").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        mismatch.fields.get("abandoned").map(String::as_str),
        Some("false")
    );
}

#[test]
fn a_persistently_unreadable_standin_space_escalates_to_one_error() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins);
    host.start();
    world.borrow_mut().fail_spaces_for = Some(standin_window_number(WindowId(1)));

    // One reconcile per generation, six generations of an unreadable member.
    for _ in 0..6 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }

    let events = standin_space_events(&diagnostics);
    let transient = events
        .iter()
        .filter(|event| {
            event
                .message
                .starts_with("stand-in Space membership unreadable")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        transient.len(),
        3,
        "the transient is bounded to its threshold: {events:?}"
    );
    assert!(
        transient
            .iter()
            .all(|event| event.level == spool_domain::DiagnosticLevel::Notice)
    );
    let persistent = events
        .iter()
        .filter(|event| event.message == "stand-in Space membership persistently unreadable")
        .collect::<Vec<_>>();
    assert_eq!(persistent.len(), 1, "{events:?}");
    assert_eq!(
        persistent[0].level,
        spool_domain::DiagnosticLevel::Error,
        "a Space that stays unreadable past the transient bound is a real anomaly"
    );
    assert_eq!(
        persistent[0]
            .fields
            .get("consecutiveFailures")
            .map(String::as_str),
        Some("4")
    );
}
