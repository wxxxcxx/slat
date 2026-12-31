//! Owner selection when two displays report the same visible Space.

use super::super::*;

pub(crate) fn duplicate_space_displays() -> Vec<DisplayInfo> {
    let mut displays = two_display_visible_spaces();
    // The inactive display is listed first and reports the active display's
    // Space. Its frame is distinct so an owner mix-up is observable in the
    // published handle geometry.
    displays.swap(0, 1);
    displays[0].current_space = Some(SpaceId(1));
    displays[1].current_space = Some(SpaceId(1));
    displays
}

pub(crate) fn cursor_after_moving_pointer(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    events: &RefCell<Vec<String>>,
    point: Point,
) -> PointerCursor {
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    let cursor = events.borrow().iter().rev().find_map(|event| {
        event
            .strip_prefix("cursor:")
            .and_then(pointer_cursor_from_debug)
    });
    cursor.expect("a pointer move presents a cursor")
}

pub(crate) fn pointer_cursor_from_debug(name: &str) -> Option<PointerCursor> {
    [
        PointerCursor::Arrow,
        PointerCursor::OpenHand,
        PointerCursor::ClosedHand,
        PointerCursor::HorizontalResize,
        PointerCursor::VerticalResize,
    ]
    .into_iter()
    .find(|cursor| format!("{cursor:?}") == name)
}

#[test]
fn a_space_reported_by_two_displays_publishes_only_the_active_owner_geometry() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(TestStandIns::default().into(), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    world.borrow_mut().displays = duplicate_space_displays();
    host.start();
    placements.borrow_mut().clear();

    host.sync_visible_spaces(false);

    let active = world.borrow().displays[1].clone();
    let expected = slat_platform_api::legacy::split_handle_placements(
        &current_view(&host.spaces).spine_tree(),
        active.visible_frame,
    );
    // The published set is the geometry *plus* the daemon's occlusion
    // difference (ADR-0045 §3). The occlusion itself is a fact about the
    // window stack, not about the display that owns the Space — but the
    // *placement* it is computed against is the owner's, so a second display
    // that computed the difference from its own frame would publish a
    // different reachable set. Comparing the geometry alone would hide that,
    // so the comparison keeps the state and the reachable rectangles too.
    let geometry = |placements: &[slat_platform_api::legacy::SplitHandlePlacement]| {
        placements
            .iter()
            .map(|placement| {
                (
                    placement.split_id,
                    placement.left_child_index,
                    placement.handle_rect,
                    placement.parent_rect,
                )
            })
            .collect::<Vec<_>>()
    };
    // The occlusion difference the daemon stamps on top of the geometry: it is
    // computed against the owning display's frame, so the full placement — not
    // just the geometry — is what proves the wrong display did not compute it.
    let reached = |placements: &[slat_platform_api::legacy::SplitHandlePlacement]| {
        placements
            .iter()
            .map(|placement| (placement.state, placement.visible_rects.clone()))
            .collect::<Vec<_>>()
    };
    {
        // The record is read in its own scope: the press below publishes a
        // fresh set (the pressed divider presents `Dragging`) and the
        // recorder's cell must be free for that write.
        let published = placements.borrow();
        let space_one: Vec<_> = published
            .iter()
            .filter(|(space, _)| *space == SpaceId(1))
            .collect();
        assert!(
            space_one
                .iter()
                .all(|(_, set)| geometry(set) == geometry(&expected)),
            "the active display owns the Space, not the first listed display: {space_one:?}"
        );
        let mut distinct = space_one
            .iter()
            .map(|(_, set)| geometry(set))
            .collect::<Vec<_>>();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            1,
            "one Space must generate one geometry set: {space_one:?}"
        );
        let mut distinct_reach = space_one
            .iter()
            .map(|(_, set)| reached(set))
            .collect::<Vec<_>>();
        distinct_reach.dedup();
        assert_eq!(
            distinct_reach.len(),
            1,
            "one Space must generate one reachable set, whichever display owns it: \
             {space_one:?}"
        );
    }

    let handle = expected.first().expect("two windows expose a split handle");
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: Point::new(
            handle.handle_rect.origin.x + handle.handle_rect.size.width / 2.0,
            handle.handle_rect.origin.y + handle.handle_rect.size.height / 2.0,
        ),
    });
    assert_eq!(
        host.split_handle_drag.space_id(),
        Some(SpaceId(1)),
        "pointer hit-testing must use the same owner display as presentation"
    );
}

#[test]
fn a_duplicate_space_hits_handles_only_inside_the_active_owner_frame() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        calls: calls.clone(),
        events: events.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(TestStandIns::default().into(), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    world.borrow_mut().displays = duplicate_space_displays();
    host.start();

    let active = world.borrow().displays[1].clone();
    let owned = slat_platform_api::legacy::split_handle_placements(
        &current_view(&host.spaces).spine_tree(),
        active.visible_frame,
    )
    .into_iter()
    .next()
    .expect("two tiled windows expose one split handle");
    let inactive_frame = world.borrow().displays[0].visible_frame;
    let inactive_geometry = slat_platform_api::legacy::split_handle_placements(
        &current_view(&host.spaces).spine_tree(),
        inactive_frame,
    )
    .into_iter()
    .next()
    .expect("the non-owner frame would yield a handle if used");

    assert_eq!(
        cursor_after_moving_pointer(&mut host, &events, handle_center(&owned)),
        PointerCursor::HorizontalResize,
        "the owner display's handle is hit-testable"
    );
    assert_eq!(
        cursor_after_moving_pointer(&mut host, &events, handle_center(&inactive_geometry)),
        PointerCursor::Arrow,
        "a non-owner display's projected handle must not be hit-testable"
    );
}

#[test]
fn a_duplicate_space_moves_its_owner_when_the_active_display_switches_away() {
    let placements = Rc::new(RefCell::new(Vec::new()));
    let interaction = RecordingInteraction {
        placements: placements.clone(),
        ..Default::default()
    };
    let (mut host, world, _) =
        host_with_state_components(TestStandIns::default().into(), Box::new(interaction));
    world.borrow_mut().windows = vec![live_window(WindowId(41)), live_window(WindowId(42))];
    world.borrow_mut().spaces = HashMap::from([
        (WindowId(41), vec![SpaceId(1)]),
        (WindowId(42), vec![SpaceId(1)]),
    ]);
    let mut displays = duplicate_space_displays();
    displays[1].spaces.as_mut().unwrap().push(SpaceInfo {
        id: SpaceId(3),
        kind: SpaceType::UserDesktop,
    });
    world.borrow_mut().displays = displays;
    host.start();
    placements.borrow_mut().clear();

    world.borrow_mut().displays[1].current_space = Some(SpaceId(3));
    host.sync_visible_spaces(false);

    let remaining = world.borrow().displays[0].clone();
    let expected = host
        .spaces
        .view(SpaceId(1))
        .map(|view| {
            slat_platform_api::legacy::split_handle_placements(
                &view.spine_tree(),
                remaining.visible_frame,
            )
        })
        .unwrap_or_default();
    assert_eq!(
        latest_placements(&placements, SpaceId(1)),
        expected,
        "when the active display leaves the Space, the remaining current display becomes its owner"
    );
    assert!(
        latest_placements(&placements, SpaceId(3)).is_empty(),
        "the new active Space has no geometry in the fixture"
    );
}
