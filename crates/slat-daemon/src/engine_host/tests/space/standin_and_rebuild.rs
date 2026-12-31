//! Misplaced stand-ins, pending rebuild rounds and Space-change surface gating.

use super::super::*;
use crate::test_support_ids::legacy_surface_to_logical;
use slat_platform_api::legacy::LogicalWindowId;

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
    host.note_focus_event(Some(WindowId(1)));
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    for id in [WindowId(3), WindowId(4), WindowId(5)] {
        world.borrow_mut().windows.push(live_window(id));
        world.borrow_mut().spaces.insert(id, vec![SpaceId(8)]);
        assert!(host.spaces.insert_into_space(
            SpaceId(8),
            legacy_surface_to_logical(id),
            Rect::new(1000.0, 25.0, 1200.0, 850.0),
            FocusOwner::None,
        ));
    }
    host.spaces.switch_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(3)));
    world.borrow_mut().focused_window = Some(WindowId(3));
    world.borrow_mut().focused_now = Some(WindowId(3));
    host.spaces.switch_space(SpaceId(7));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));

    // First entry: the focus event names the source Space's window, so the
    // target Space owns no focus and the move appends at its tail.
    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![
            LogicalWindowId(3),
            LogicalWindowId(4),
            LogicalWindowId(5),
            LogicalWindowId(1)
        ]
    );

    // Move back left, which records departure slot 1 in Space 8. The moving
    // window now lives in Space 8, so the engine has to be on Space 8 with it
    // focused for the command to find it.
    host.spaces.switch_space(SpaceId(8));
    assert!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids()
            .contains(&LogicalWindowId(1)),
        "the moved window is a member of Space 8's chain"
    );
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Id(DisplayId("left".into())),
            false,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![LogicalWindowId(3), LogicalWindowId(4), LogicalWindowId(5)],
        "the source Space keeps its remaining chain"
    );

    // Re-enter with the target Space's focus now on 5. The departure-slot
    // restore wins over "insert after the current focus", because the generic
    // insert path owns that rule for every return to a Known Space.
    host.spaces.switch_space(SpaceId(8));
    host.note_focus_event(Some(WindowId(5)));
    world.borrow_mut().focused_window = Some(WindowId(5));
    world.borrow_mut().focused_now = Some(WindowId(5));
    host.spaces.switch_space(SpaceId(7));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    assert_eq!(
        host.focused_window_id(),
        Some(WindowId(1)),
        "the engine is on the source Space with the moving window focused"
    );
    assert_eq!(
        host.move_focused_container_to_display(
            slat_platform_api::legacy::DisplayTarget::Direction(FocusDirection::Right),
            false,
        ),
        slat_platform_api::legacy::ContainerMoveOutcome::Moved
    );
    assert_eq!(
        host.spaces
            .tree_for_space(SpaceId(8))
            .unwrap()
            .all_window_ids(),
        vec![
            LogicalWindowId(3),
            LogicalWindowId(4),
            LogicalWindowId(5),
            LogicalWindowId(1)
        ],
        "a re-entry restores the recorded departure slot; only one Space owns the focus event"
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
        decoded_rgba: None,
    };
    host.standins
        .seed_screenshot(LogicalWindowId(1), screenshot.clone());
    let target = *standins
        .targets
        .borrow()
        .get(&LogicalWindowId(1))
        .expect("the proxy registered a snapshot target");
    let writes_before = world.borrow().writes;
    let live_reads_before = world.borrow().live_read_ids.len();

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "retire:1", "present:1"],
        "the misplaced stand-in is destroyed and presented again exactly once"
    );
    let presentations = standins.presentations.borrow();
    let original_rect = presentations[0].1;
    let (rebuilt_window, rebuilt_rect, rebuilt_content) =
        presentations.last().expect("a rebuild present");
    assert_eq!(*rebuilt_window, LogicalWindowId(1));
    assert_eq!(
        *rebuilt_rect, original_rect,
        "the rebuild reuses the layout rect Slat already remembers instead of a live frame"
    );
    assert_eq!(
        *rebuilt_content,
        StandInContent::Snapshot(Some(screenshot)),
        "the rebuild reuses the screenshot captured before dismiss cleared the cache"
    );
    assert_eq!(
        standins.registered.borrow().last(),
        Some(&(LogicalWindowId(1), target)),
        "the rebuild re-registers the target of the unchanged layout projection"
    );
    assert_eq!(
        world.borrow().writes,
        writes_before,
        "rebuilding a stand-in never writes a real window"
    );
    assert!(
        !world.borrow().live_read_ids[live_reads_before..]
            .contains(&standin_window_number(LogicalWindowId(1))),
        "rebuilding a stand-in never reads the real window's live frame"
    );
    assert!(
        standins.frame_reads.borrow().is_empty(),
        "the rebuild path does not need the stand-in's own frame"
    );

    assert_eq!(
        diagnostics.category(),
        slat_platform_api::legacy::DiagnosticCategory::StandinSpace,
        "stand-in Space events must use the presentation host's own reporter"
    );
    let notices = standin_space_events(&diagnostics);
    assert_eq!(notices.len(), 3, "{notices:?}");
    assert!(
        notices
            .iter()
            .all(|event| event.level == slat_platform_api::legacy::DiagnosticLevel::Notice)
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
    world.borrow_mut().fail_spaces_for = Some(standin_window_number(LogicalWindowId(1)));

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
            .all(|event| event.level == slat_platform_api::legacy::DiagnosticLevel::Notice)
    );
    let persistent = events
        .iter()
        .filter(|event| event.message == "stand-in Space membership persistently unreadable")
        .collect::<Vec<_>>();
    assert_eq!(persistent.len(), 1, "{events:?}");
    assert_eq!(
        persistent[0].level,
        slat_platform_api::legacy::DiagnosticLevel::Error,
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

#[test]
fn a_target_space_visibility_flip_allows_a_new_rebuild_round() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    for _ in 0..4 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    let abandoned = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space rebuild abandoned")
        .count();
    assert_eq!(abandoned, 1, "the window abandons after three failures");

    // The target Space leaves the foreground and comes back: one visibility
    // flip clears the abandonment flag and allows a new round.
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    world.borrow_mut().space = SpaceId(7);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let rebuild_counts = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("rebuildCount").cloned())
        .collect::<Vec<_>>();
    assert_eq!(
        rebuild_counts.last().map(String::as_str),
        Some("0"),
        "the new round starts from a zero failure count: {rebuild_counts:?}"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "stand-in Space stand-in rebuilt"),
        "the flip allows one more rebuild attempt"
    );
}

/// Item #170 P1: an abandoned rebuild re-presents a placeholder. Before this
/// fix it presented without registering a snapshot worker, so the fresh
/// platform window had no capture chain and stayed blank glass for the rest
/// of its life.
#[test]
fn an_abandoned_rebuild_keeps_a_snapshot_worker_for_its_placeholder() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());
    host.start();
    for _ in 0..4 {
        host.on_system_event(SystemEvent::SpaceChanged);
        host.on_tick();
    }
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "stand-in Space rebuild abandoned")
            .count(),
        1,
        "the window abandons after three failed rebuilds"
    );

    // `dismiss` drops the registration; the abandon placeholder must restore
    // it from the same Layout Memory projection as its rect.
    assert!(
        standins.targets.borrow().contains_key(&LogicalWindowId(1)),
        "the abandoned placeholder still has a snapshot target: {:?}",
        standins.registered.borrow()
    );
    assert!(
        standins
            .presented
            .borrow()
            .contains_key(&LogicalWindowId(1)),
        "the placeholder is back on screen"
    );
}

#[test]
fn a_window_that_moved_while_pending_rebuilds_in_its_current_space() {
    let standins = RecordingEngineStandIns::default();
    let (mut host, world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(7)), standins.clone());
    host.start();
    world
        .borrow_mut()
        .spaces
        .insert(standin_window_number(LogicalWindowId(1)), vec![SpaceId(8)]);
    world.borrow_mut().space = SpaceId(8);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1", "retire:1"]
    );

    // The real window moves to another Known Space while its rebuild is
    // pending.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(9)]);
    world.borrow_mut().space = SpaceId(9);
    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    let expected_spaces = diagnostics
        .0
        .borrow()
        .iter()
        .filter(|event| event.message == "stand-in Space mismatch detected")
        .filter_map(|event| event.fields.get("expectedSpace").cloned())
        .collect::<Vec<_>>();
    assert_eq!(
        expected_spaces.last().map(String::as_str),
        Some("9"),
        "the rebuild follows the window into its current Space: {expected_spaces:?}"
    );
    let rebuild_rect = standins.presentations.borrow().last().map(|entry| entry.1);
    assert_eq!(
        rebuild_rect,
        Some(DomainRect::new(6.0, 31.0, 988.0, 738.0)),
        "the rebuild uses the current Space's cached rect"
    );
}

#[test]
fn space_change_never_presents_surfaces_for_a_space_no_display_shows() {
    let (mut host, world, _) = host_with_ax_focus_in_a_hidden_space();
    // The user just left Space 7; `SpaceChanged` reaches the daemon before the
    // next reconcile adopts the new Space, so the engine still names the Space
    // it is leaving.
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    world.borrow_mut().backdrop.clear();
    world.borrow_mut().backdrop_spaces.clear();

    host.on_system_event(SystemEvent::SpaceChanged);

    let world = world.borrow();
    let presented_on_the_invisible_space = world
        .backdrop_spaces
        .iter()
        .zip(&world.backdrop)
        .filter(|(space, surfaces)| **space == Some(SpaceId(8)) && surfaces.is_some())
        .count();
    assert_eq!(
        presented_on_the_invisible_space, 0,
        "a per-Space window binds to the frontmost Space on first order-in; \
         Space 8 must not receive surfaces while Space 7 is the only visible Space: {:?}",
        world.backdrop_spaces
    );
    assert!(
        world
            .backdrop_spaces
            .iter()
            .zip(&world.backdrop)
            .any(|(space, surfaces)| *space == Some(SpaceId(8)) && surfaces.is_none()),
        "the stale Space must be cleared, not left holding its last surfaces: {:?}",
        world.backdrop_spaces
    );
}

#[test]
fn a_misplaced_standin_moves_directly_before_retire_when_move_succeeds() {
    let standins = RecordingEngineStandIns::default();
    *standins.space_move_succeeds.borrow_mut() = true;
    let (mut host, _world, diagnostics) =
        host_with_standin_space_probe(proxied_window_world(SpaceId(8)), standins.clone());

    host.start();
    let screenshot = WindowScreenshot {
        data: vec![7],
        pixel_width: 10,
        pixel_height: 5,
        decoded_rgba: None,
    };
    host.standins
        .seed_screenshot(LogicalWindowId(1), screenshot.clone());

    host.on_system_event(SystemEvent::SpaceChanged);
    host.on_tick();

    assert_eq!(
        standins.space_move_calls.borrow().as_slice(),
        &[(LogicalWindowId(1), SpaceId(7))],
        "misplaced reconciliation tries the direct move to the expected Space"
    );
    assert_eq!(
        standins.events.borrow().as_slice(),
        &["present:1"],
        "the direct move preserves the stand-in without retire or rebuild"
    );
    assert_eq!(
        host.standins.cached_screenshot(LogicalWindowId(1)),
        Some(&screenshot),
        "the screenshot survives the misplaced reconciliation move"
    );
    assert!(
        diagnostics
            .0
            .borrow()
            .iter()
            .any(|event| event.message == "stand-in moved to target Space"),
        "the misplaced move records a bounded Notice"
    );
}
