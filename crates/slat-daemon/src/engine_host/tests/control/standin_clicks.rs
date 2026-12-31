//! Stand-in clicks: Space membership, activation and the press lifecycle.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn clicking_a_stand_in_focuses_and_activates_the_real_window() {
    let (mut host, world, _) = host_with_state_and_stand_ins(TestStandIns::default().into());
    host.start();
    host.standins.present(
        LogicalWindowId(1),
        Rect::new(0.0, 25.0, 500.0, 750.0),
        StandInContent::Snapshot(None),
    );
    import_world(
        &mut host.spaces,
        KnownSpaceWorld::current()
            .tiled(drag_tree())
            .focused_on_window(WindowId(1))
            .focused_on_window(WindowId(2)),
    );
    world.borrow_mut().activated.clear();
    let _ = host.scheduler.take_for_tick();

    world.borrow_mut().pointer = Point::new(250.0, 400.0);
    world.borrow_mut().hit_test_order.clear();
    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseDown {
        modifiers: slat_platform_api::legacy::KeyModifiers::empty(),
        origin: PointerOrigin::Local,
        point: pointer,
    });

    system_focused(&world, Some(WindowId(1)));

    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
    assert_eq!(world.borrow().activated, vec![WindowId(1)]);

    let pointer = world.borrow().pointer;
    host.on_pointer_event(PointerEvent::MouseUp {
        origin: PointerOrigin::Local,
        point: pointer,
    });
}

#[test]
fn clicking_a_stand_in_outside_the_visible_space_does_not_activate() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    // The engine still believes the stand-in's window is here; only the live
    // Space membership says it belongs elsewhere. A stale engine must not be
    // what keeps an activation on the pointer path safe.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_slat_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_in_the_visible_space_activates_it_once() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), None);

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
    assert_eq!(host.focused_window_id(), Some(WindowId(1)));
}

#[test]
fn clicking_a_stand_in_with_unreadable_space_membership_does_not_activate() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), None);
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_slat_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_while_no_space_is_readable_does_not_activate() {
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: None,
        current_space: None,
        name: "Main".into(),
        is_active: true,
    };
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), Some(vec![display]));
    world.borrow_mut().fail_active_space = true;

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_click_was_not_a_slat_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_on_another_display_does_not_activate() {
    let (mut host, world) = host_with_stand_in_click_target(
        Rect::new(1000.0, 25.0, 500.0, 750.0),
        Some(side_by_side_displays(SpaceId(7), SpaceId(8))),
    );
    // Window 1 belongs to the left display's Space; the click is on the right
    // display, where another Space is visible.
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(7)]);

    click_pointer_at(&mut host, &world, Point::new(1400.0, 400.0));

    assert_click_was_not_a_slat_interaction(&host, &world);
}

#[test]
fn clicking_a_stand_in_in_the_pointer_display_space_activates_it() {
    let (mut host, world) = host_with_stand_in_click_target(
        Rect::new(1000.0, 25.0, 500.0, 750.0),
        Some(side_by_side_displays(SpaceId(7), SpaceId(8))),
    );
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);

    click_pointer_at(&mut host, &world, Point::new(1400.0, 400.0));

    assert_eq!(world.borrow().activated, vec![WindowId(1)]);
}

#[test]
fn clicking_a_stand_in_off_every_display_falls_back_to_the_active_space() {
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(2000.0, 25.0, 500.0, 750.0), None);

    click_pointer_at(&mut host, &world, Point::new(2200.0, 400.0));

    assert_eq!(
        world.borrow().activated,
        vec![WindowId(1)],
        "with no display under the pointer the active Space decides"
    );
}

#[test]
fn clicking_a_stand_in_on_a_display_without_a_current_space_uses_the_active_space() {
    let display = DisplayInfo {
        id: DisplayId("main".into()),
        frame: Rect::new(0.0, 0.0, 1000.0, 800.0),
        visible_frame: Rect::new(0.0, 25.0, 1000.0, 750.0),
        menu_bar_height: 25.0,
        spaces: Some(vec![SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        }]),
        current_space: None,
        name: "Main".into(),
        is_active: true,
    };
    let (mut host, world) =
        host_with_stand_in_click_target(Rect::new(0.0, 25.0, 500.0, 750.0), Some(vec![display]));

    click_pointer_at(&mut host, &world, Point::new(250.0, 400.0));

    assert_eq!(
        world.borrow().activated,
        vec![WindowId(1)],
        "a display without a current Space falls back to the active Space"
    );
}

/// The control button opens a grace period that owns its window's frame. A
/// snapshot resize that lands inside it must come back as `Deferred` (not as a
/// written ratio), and the same stand-in must get its resize written once the
/// grace period is over.
#[test]
fn a_resize_deferred_by_a_control_action_grace_is_written_once_the_grace_ends() {
    let runtime = Rc::new(RefCell::new(RecordingSnapshotRuntime::default()));
    let writer = RecordingParkWriter::default();
    let parks = writer.parks.clone();
    let mut managed = StandInHost::new(
        StandInHostPorts {
            presenter: Box::new(RecordingPlatformPresenter::default()),
            snapshots: Box::new(runtime.clone()),
            writer: Box::new(writer),
            window_reading: Box::new(ScriptedDesktop::default()),
            display_reading: Box::new(ScriptedDesktop::default()),
            diagnostics: Box::new(TestDiagnostics::default()),
        },
        500,
    );
    managed.present(
        LogicalWindowId(1),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    managed.register_snapshot(
        LogicalWindowId(1),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: slat_platform_api::legacy::Size::new(800.0, 400.0),
        },
    );
    let (mut host, world, _diagnostics) = host_with_state_and_config(
        LayoutConfig::default(),
        managed,
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    prepare_control_world(&world);
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));
    assert!(
        host.controls_are_pending_for(LogicalWindowId(1)),
        "the minimize action owns the window until a fact or the timeout ends it"
    );

    host.set_standin_control_grace_deadline(
        LogicalWindowId(1),
        Instant::now() + Duration::from_secs(60),
    );
    let frame = DomainRect::new(1919.0, 1079.0, 800.0, 400.0);
    let generation = runtime
        .borrow()
        .last_generation(WindowId(1))
        .expect("the stand-in has a registered snapshot target");
    runtime
        .borrow()
        .queue_resize_request(WindowId(1), generation, frame);

    // The two engine-loop boundary steps, without the unrelated reconcile: this
    // fixture's window is not a layout Snapshot Proxy, so a full sync would
    // dismiss the stand-in for reasons outside this ticket.
    host.expire_standin_control_actions();
    host.standins.drain_events();

    assert_eq!(
        runtime.borrow().completions.borrow().as_slice(),
        &[(WindowId(1), generation, ResizeCompletion::Deferred)],
        "a resize skipped by the grace period is never reported as written"
    );
    assert!(
        parks.borrow().is_empty(),
        "the grace period keeps the real window's frame untouched"
    );

    host.set_standin_control_grace_deadline(LogicalWindowId(1), Instant::now());
    // Drain the same two boundary steps `on_tick` runs, without the unrelated
    // reconcile: this fixture's window is not a layout Snapshot Proxy, so a
    // full sync would dismiss the stand-in for reasons outside this ticket.
    host.expire_standin_control_actions();
    assert!(
        !host.controls_are_pending_for(LogicalWindowId(1)),
        "the grace expires when no fact confirmed the action"
    );
    host.standins.drain_events();

    // The worker's next refresh asks again once the grace is over; the retry
    // itself is covered in `snapshot_worker`, here the engine must write it.
    let generation = runtime
        .borrow()
        .last_generation(WindowId(1))
        .expect("the stand-in still has its snapshot target");
    runtime
        .borrow()
        .queue_resize_request(WindowId(1), generation, frame);
    host.standins.drain_events();

    assert_eq!(
        parks.borrow().as_slice(),
        &[(WindowId(1), frame)],
        "after the grace the same stand-in's resize reaches the platform writer"
    );
    assert_eq!(
        runtime.borrow().completions.borrow().last(),
        Some(&(WindowId(1), generation, ResizeCompletion::Completed))
    );
}

#[test]
fn a_hidden_standin_click_never_starts_a_control_press() {
    let (mut host, _world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();

    // No hover yet: the cluster is not visible, so this is an ordinary click.
    assert!(!host.begin_standin_control_press(close_control_center()));
}

#[test]
fn dragging_off_the_button_cancels_the_press() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(close_control_center());

    assert!(host.begin_standin_control_press(close_control_center()));
    assert!(host.update_standin_control_drag(Point::new(300.0, 200.0)));
    assert!(
        !host.finish_standin_control_press(Point::new(300.0, 200.0)),
        "the drag already consumed the press, so MouseUp has nothing to dispatch"
    );

    assert!(
        world.borrow().closed.is_empty(),
        "a drag out of the button cancels the action"
    );
    assert_eq!(world.borrow().interactive_writes, 0);
}
