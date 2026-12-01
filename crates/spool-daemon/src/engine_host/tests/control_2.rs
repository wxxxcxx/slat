use super::*;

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
    let mut managed = ManagedStandIns::new(
        Box::new(RecordingPlatformPresenter::default()),
        Box::new(runtime.clone()),
        Box::new(writer),
        Box::new(ScriptedDesktop::default()),
        Box::new(ScriptedDesktop::default()),
        Box::new(TestDiagnostics::default()),
    );
    managed.present(
        WindowId(1),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    managed.register_snapshot(
        WindowId(1),
        SnapshotTarget {
            target_aspect_ratio: 2.0,
            best_capture_size: spool_domain::Size::new(800.0, 400.0),
        },
    );
    let (mut host, world, _diagnostics) = host_with_state_and_config(
        LayoutConfig::default(),
        Box::new(managed),
        Box::new(TestInteraction),
        Box::new(FakeStageManager::default()),
    );
    prepare_control_world(&world);
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(minimize_control_center());
    assert!(host.begin_standin_control_press(minimize_control_center()));
    assert!(host.finish_standin_control_press(minimize_control_center()));
    assert!(
        host.controls_are_pending_for(WindowId(1)),
        "the minimize action owns the window until a fact or the timeout ends it"
    );

    host.set_standin_control_grace_deadline(WindowId(1), Instant::now() + Duration::from_secs(60));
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

    host.set_standin_control_grace_deadline(WindowId(1), Instant::now());
    // Drain the same two boundary steps `on_tick` runs, without the unrelated
    // reconcile: this fixture's window is not a layout Snapshot Proxy, so a
    // full sync would dismiss the stand-in for reasons outside this ticket.
    host.expire_standin_control_actions();
    assert!(
        !host.controls_are_pending_for(WindowId(1)),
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
    assert!(!host.begin_standin_control_press(Point::new(10.0, 10.0)));
}

#[test]
fn dragging_off_the_button_cancels_the_press() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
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

#[test]
fn the_z_order_guard_refuses_a_click_covered_by_another_window() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // The covering window lives in the pointer's Visible Space, so it really
        // is in front of the stand-in on the Space the user is looking at.
        world.spaces.insert(WindowId(999), vec![SpaceId(7)]);
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert!(
        world.borrow().closed.is_empty(),
        "the stand-in is not topmost, so the click belongs to the window above it"
    );
    assert_eq!(world.borrow().interactive_writes, 0);
}

#[test]
fn the_z_order_guard_never_waits_for_an_ax_snapshot() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // The AX inventory is invalidated for good, which is the state a press
        // almost always finds: the window writes and Space events before it
        // keep retiring the snapshot generation.
        world.fail_windows = true;
        world.fail_windows_until_snapshot_ensured = true;
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "the WindowServer order is readable, so the click dispatches"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        0,
        "the guard never waits for a fresh AX generation"
    );
}

#[test]
fn the_z_order_guard_ignores_spools_click_through_overlay() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        // The Floating interaction overlay covers the whole display at a higher
        // level than the stand-in, but its private WindowServer event shape
        // makes every pixel outside a handle click-through, so it cannot own
        // this press.
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(500),
                WindowLayer::Floating,
                DomainRect::new(0.0, 0.0, 1000.0, 800.0),
                true,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(world.borrow().closed, vec![WindowId(1)]);
}

#[test]
fn a_window_in_front_that_does_not_cover_the_pointer_never_masks() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            // In front of the stand-in in the WindowServer order, but nowhere
            // near the control the press lands on.
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(500.0, 400.0, 200.0, 100.0),
                false,
            ),
            stand_in,
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a window in front of the stand-in cannot own a press outside its own bounds"
    );
}

#[test]
fn a_lower_layer_window_listed_before_the_stand_in_does_not_mask() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            hit_test_window(
                WindowId(999),
                WindowLayer::Other(-1),
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
            stand_in,
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a lower WindowServer level is below the stand-in whatever the list order"
    );
}

#[test]
fn a_window_behind_the_stand_in_does_not_mask_it() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            stand_in,
            hit_test_window(
                WindowId(999),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(
        world.borrow().closed,
        vec![WindowId(1)],
        "a window behind the stand-in owns no part of this press"
    );
}

#[test]
fn a_higher_layer_window_masks_the_stand_in_whatever_the_enumeration_order() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        world.spaces.insert(WindowId(999), vec![SpaceId(7)]);
        let stand_in = world.hit_test_order[0].clone();
        world.hit_test_order = vec![
            stand_in,
            hit_test_window(
                WindowId(999),
                WindowLayer::Floating,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                false,
            ),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert!(
        world.borrow().closed.is_empty(),
        "the WindowServer level dominates stacking, so a floating window above masks"
    );
}

#[test]
fn a_fully_transparent_window_does_not_mask_the_stand_in() {
    let (mut host, world, _standins, _diagnostics) = control_host();
    {
        let mut world = world.borrow_mut();
        let mut helper = hit_test_window(
            WindowId(999),
            WindowLayer::Normal,
            DomainRect::new(0.0, 0.0, 400.0, 300.0),
            false,
        );
        // Invisible helper windows are present in the list but the WindowServer
        // skips them when it hit tests.
        helper.snapshot = Some(WindowSnapshot {
            alpha: 0.0,
            sharing_state: 0,
            raw_layer: 0,
        });
        world.hit_test_order.insert(0, helper);
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert_eq!(world.borrow().closed, vec![WindowId(1)]);
}

#[test]
fn the_z_order_guard_refuses_a_click_covered_by_another_stand_in() {
    let (mut host, world, mut standins, _diagnostics) = control_host();
    standins.present(
        WindowId(2),
        DomainRect::new(0.0, 0.0, 400.0, 300.0),
        StandInContent::Snapshot(None),
    );
    {
        let mut world = world.borrow_mut();
        world
            .spaces
            .insert(standin_window_number(WindowId(2)), vec![SpaceId(7)]);
        world.hit_test_order = vec![
            hit_test_window(
                standin_window_number(WindowId(2)),
                WindowLayer::Normal,
                DomainRect::new(0.0, 0.0, 400.0, 300.0),
                true,
            ),
            world.hit_test_order[0].clone(),
        ];
    }
    host.refresh_standin_control_capabilities();
    host.update_standin_control_hover(Point::new(10.0, 10.0));

    assert!(host.begin_standin_control_press(Point::new(10.0, 10.0)));
    assert!(host.finish_standin_control_press(Point::new(10.0, 10.0)));

    assert!(
        world.borrow().closed.is_empty(),
        "another presented stand-in is a Spool window that owns presses, so it masks"
    );
}
