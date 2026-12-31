//! Split Divider hover, occlusion and the resize cursor.

use super::super::*;

/// The Space and display `host_with_state` installs for a drag fixture.
const SPACE: SpaceId = SpaceId(7);

/// A tiled host whose Split Divider hover is the subject of a test, plus the
/// interaction recorder that sees each delivered placement.
fn divider_host() -> (
    EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    Rc<RefCell<TestWorld>>,
    RecordingInteraction,
    TestDiagnostics,
) {
    let interaction = RecordingInteraction::default();
    let (mut host, world, diagnostics) = host_with_state_components(
        TestStandIns::default().into(),
        Box::new(interaction.clone()),
    );
    host.start();
    install_drag_tree(&mut host);
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    host.present_current_interaction();
    (host, world, interaction, diagnostics)
}

/// The one Split Divider of `drag_tree`, from the geometry the presenter last
/// received, so a test judges what the platform was handed.
fn delivered_divider(
    interaction: &RecordingInteraction,
) -> slat_platform_api::legacy::SplitHandlePlacement {
    latest_placements(&interaction.placements, SPACE)
        .into_iter()
        .next()
        .expect("two tiled windows present one Split Divider")
}

/// Puts a foreign window covering `rect` at the front of the stack and lets the
/// daemon consume the mark the fact schedules.
fn cover_with_normal_window(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
    rect: Rect,
) {
    world.borrow_mut().hit_test_order = vec![hit_test_window(
        WindowId(9),
        WindowLayer::Normal,
        rect,
        false,
    )];
    host.on_window_fact(WindowFactChange::Moved(WindowId(9)));
    host.on_tick();
}

#[test]
fn an_uncovered_divider_pixel_hovers_and_takes_the_resize_cursor() {
    let (mut host, world, interaction, _diagnostics) = divider_host();
    world.borrow_mut().hit_test_order = vec![];
    let handle = delivered_divider(&interaction).handle_rect;
    let point = Point::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y + handle.size.height / 2.0,
    );

    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });

    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Hover,
        "the pointer is on a visible divider pixel"
    );
    assert_eq!(
        host.overlay_reveal
            .divider_state(&delivered_divider(&interaction)),
        slat_platform_api::legacy::SplitDividerState::Hover
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "cursor:HorizontalResize"),
        "a vertical seam takes the horizontal resize cursor: {:?}",
        interaction.events.borrow()
    );
}

#[test]
fn a_fully_covered_divider_never_reveals_and_keeps_the_arrow() {
    let (mut host, world, interaction, _diagnostics) = divider_host();
    let handle = delivered_divider(&interaction).handle_rect;
    let point = Point::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y + handle.size.height / 2.0,
    );
    cover_with_normal_window(&mut host, &world, Rect::new(0.0, 0.0, 10_000.0, 10_000.0));
    assert!(
        !host
            .overlay_reveal
            .divider_reveals_at(&delivered_divider(&interaction), point),
        "the test's occluder really covers the hot zone"
    );
    interaction.events.borrow_mut().clear();

    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });

    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Idle,
        "a pixel behind a normal window is not divider pixels"
    );
    assert_eq!(
        interaction
            .events
            .borrow()
            .iter()
            .rfind(|event| event.starts_with("cursor:"))
            .map(String::as_str),
        Some("cursor:Arrow"),
        "the pointer belongs to the window above the divider"
    );
}

#[test]
fn only_the_uncovered_segment_of_a_partly_covered_divider_reveals() {
    let (mut host, world, interaction, _diagnostics) = divider_host();
    let handle = delivered_divider(&interaction).handle_rect;
    // The occluder starts at the seam's midline, so the left half survives.
    let occluder = Rect::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y - 50.0,
        handle.size.width,
        handle.size.height + 100.0,
    );
    cover_with_normal_window(&mut host, &world, occluder);
    let covered_point = Point::new(
        occluder.origin.x + 2.0,
        handle.origin.y + handle.size.height / 2.0,
    );
    let visible_point = Point::new(
        handle.origin.x + 1.0,
        handle.origin.y + handle.size.height / 2.0,
    );
    let divider = delivered_divider(&interaction);
    assert!(
        !host
            .overlay_reveal
            .divider_reveals_at(&divider, covered_point),
        "the covered half is occluded"
    );
    assert!(
        host.overlay_reveal
            .divider_reveals_at(&divider, visible_point),
        "the left half of the hot zone survives the occluder"
    );

    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point: covered_point,
    });
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Idle,
        "the covered half is the window's pixels"
    );

    interaction.events.borrow_mut().clear();
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point: visible_point,
    });
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Hover,
        "the surviving segment still reveals"
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "cursor:HorizontalResize"),
        "the surviving segment still takes the resize cursor: {:?}",
        interaction.events.borrow()
    );
}

#[test]
fn a_press_on_the_seam_paints_dragging_and_the_release_restores_hover() {
    let (mut host, world, interaction, _diagnostics) = divider_host();
    world.borrow_mut().hit_test_order = vec![];
    let handle = delivered_divider(&interaction).handle_rect;
    let point = Point::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y + handle.size.height / 2.0,
    );
    // The real sequence starts with motion: a press arrives on a divider the
    // pointer already revealed.
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Hover,
        "the pointer already revealed the divider"
    );

    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
    assert!(
        host.split_handle_drag.is_active(),
        "a press on visible divider pixels arms the drag"
    );
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Dragging,
        "the pressed divider is painted as the dragged one"
    );

    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point,
    });
    assert!(!host.split_handle_drag.is_active());
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Hover,
        "the release re-judges the pointer, still on the seam"
    );
}

/// Regression: a divider the pointer revealed keeps its membership verdict
/// cached, so the release has to invalidate that cache — otherwise the press
/// and release on the same pixel leave the line painted `Idle` even though the
/// pointer never left the seam.
#[test]
fn a_revealed_divider_returns_to_hover_after_a_press_and_release_on_the_same_pixel() {
    let (mut host, world, interaction, _diagnostics) = divider_host();
    world.borrow_mut().hit_test_order = vec![];
    let handle = delivered_divider(&interaction).handle_rect;
    let point = Point::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y + handle.size.height / 2.0,
    );

    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Hover
    );
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Dragging
    );

    // No motion between the press and the release: the pointer is on exactly
    // the pixel the pre-press hover judged.
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point,
    });

    assert!(
        !host.split_handle_drag.is_active(),
        "the release ended the Split Handle drag"
    );
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Hover,
        "the pointer never left the seam, so the line returns to Hover, not Idle"
    );
    assert!(
        interaction
            .events
            .borrow()
            .iter()
            .rfind(|event| event.starts_with("cursor:"))
            .is_some_and(|event| event == "cursor:HorizontalResize"),
        "the released pointer still reveals the seam: {:?}",
        interaction.events.borrow()
    );
}

#[test]
fn a_press_on_a_covered_divider_pixel_arms_nothing() {
    let (mut host, world, interaction, _diagnostics) = divider_host();
    let handle = delivered_divider(&interaction).handle_rect;
    let point = Point::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y + handle.size.height / 2.0,
    );
    cover_with_normal_window(&mut host, &world, Rect::new(0.0, 0.0, 10_000.0, 10_000.0));
    interaction.events.borrow_mut().clear();

    // A click on the seam while a normal window covers it is delivered to that
    // window, so only the global monitor sees it. The press must not arm: the
    // Underlay is below normal windows and the click belongs to the window
    // above (ADR-0038).
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Global,
        point,
    });
    assert!(
        !host.split_handle_drag.is_active(),
        "a covered pixel must not arm a Split Handle drag"
    );
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Idle,
        "the covered divider never paints Dragging"
    );
    assert!(
        !interaction
            .events
            .borrow()
            .iter()
            .any(|event| event == "cursor:HorizontalResize"),
        "a covered pixel takes no resize cursor: {:?}",
        interaction.events.borrow()
    );
}

#[test]
fn an_unreadable_stack_hides_every_divider_and_reports_once() {
    let (mut host, world, interaction, diagnostics) = divider_host();
    world.borrow_mut().hit_test_order = vec![];
    let handle = delivered_divider(&interaction).handle_rect;
    let point = Point::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y + handle.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Hover
    );

    // The stack read is event-driven: a window fact is what asks for the next
    // read, so the outage only becomes visible on the following trigger.
    world.borrow_mut().fail_hit_test_order = true;
    host.overlay_reveal.mark_stack_dirty();
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Idle,
        "an unreadable stack fails closed"
    );
    host.overlay_reveal.mark_stack_dirty();
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        diagnostics
            .0
            .borrow()
            .iter()
            .filter(|event| event.message == "overlay reveal visibility unreadable")
            .count(),
        1,
        "one diagnostic per outage episode: {:?}",
        diagnostics.0.borrow()
    );
}

/// Regression (symptom 1): the exit debounce was only ever started by a
/// `MouseMoved` that judged the pointer outside. A motion event that never
/// reached the daemon pinned the line on screen forever. The engine tick now
/// re-reads where the pointer actually is.
#[test]
fn a_missed_mouse_moved_still_hides_the_divider_when_the_tick_reads_the_pointer() {
    let (mut host, world, interaction, _diagnostics) = divider_host();
    world.borrow_mut().hit_test_order = vec![];
    let handle = delivered_divider(&interaction).handle_rect;
    let point = Point::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y + handle.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Hover
    );

    // The pointer left the seam, but no MouseMoved reached the daemon: only
    // the desktop's own reading knows where it is.
    world.borrow_mut().pointer = Point::new(0.0, 0.0);
    let start = Instant::now();
    host.advance_overlay_reveal(start);
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Hover,
        "the exit is debounced, not instant"
    );

    host.advance_overlay_reveal(start + Duration::from_millis(120));
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Idle,
        "the tick's pointer read starts and finishes the exit on its own"
    );
}

/// Regression (symptom 3): releasing the drag outside the seam must drop the
/// line to `Idle`, never leave the `Dragging` highlight behind even though the
/// stale tiled windows still cover the seam's old pixels.
#[test]
fn a_release_outside_the_seam_drops_the_dragging_line_to_idle() {
    let (mut host, world, interaction, _diagnostics) = divider_host();
    world.borrow_mut().hit_test_order = vec![];
    let handle = delivered_divider(&interaction).handle_rect;
    let point = Point::new(
        handle.origin.x + handle.size.width / 2.0,
        handle.origin.y + handle.size.height / 2.0,
    );
    host.on_pointer_event(PointerEvent::MouseMoved {
        origin: PointerOrigin::Local,
        point,
    });
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point,
    });
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Dragging
    );

    let outside = Point::new(point.x, handle.origin.y - 100.0);
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: outside,
    });

    assert!(
        !host.split_handle_drag.is_active(),
        "the release ended the Split Handle drag"
    );
    assert_eq!(
        delivered_divider(&interaction).state,
        slat_platform_api::legacy::SplitDividerState::Idle,
        "a release away from the seam retracts the line"
    );
}
