use super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn dump_snapshot_groups_tiling_and_floating_windows_without_live_reads() {
    let (mut host, world, _) = host_with_state();
    let floating = live_window(WindowId(3));
    world.borrow_mut().windows.push(floating);
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(3), vec![SpaceId(7)]);
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(3));
    host.spaces.focus_floating_window(LogicalWindowId(3));
    world.borrow_mut().writes = 0;
    world.borrow_mut().live_read_ids.clear();
    world.borrow_mut().reads = 0;
    world.borrow_mut().limits_reads = 0;

    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();

    assert_eq!(snapshot.schema, slat_ipc::RPC_SCHEMA);
    assert_eq!(snapshot.displays.len(), 1);
    let windows = &snapshot.displays[0].spaces[0].windows;
    assert_eq!(windows.len(), 3);
    assert!(windows[0].slot.is_some());
    assert!(windows[1].slot.is_some());
    assert_eq!(windows[2].layer, slat_ipc::DumpLayer::Floating);
    assert_eq!(windows[2].window_id, 3);
    assert!(windows[2].focused);
    assert!(windows[2].onscreen);
    assert_eq!(windows[2].visible, Some(true));
    assert!(
        windows[2].layout.is_none(),
        "a new float has no remembered layout yet"
    );
    assert_eq!(world.borrow().live_read_ids, Vec::<WindowId>::new());
    assert_eq!(world.borrow().reads, 0);
    assert_eq!(world.borrow().limits_reads, 0);
    assert_eq!(world.borrow().writes, 0);
}

/// `kCGWindowIsOnscreen` is not Space-scoped: WindowServer can report a window
/// as on screen while the display shows a different Space. The dump must not
/// turn that into `visible`.
#[test]
fn dump_does_not_mark_a_window_on_another_space_as_visible() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world
        .borrow_mut()
        .spaces
        .insert(WindowId(1), vec![SpaceId(8)]);
    assert!(world.borrow().windows[0].window.is_on_screen);

    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let window = rows.iter().find(|window| window.window_id == 1).unwrap();
    assert!(
        window.onscreen,
        "the Space-independent WindowServer fact stays readable: {window:?}"
    );
    assert_eq!(
        window.visible,
        Some(false),
        "a window on another Space is not visible here: {window:?}"
    );
}

/// The dump groups every Space under the display that owns it, using the same
/// rule as presentation and restore (ADR-0035). `left` only lists Space 7 next
/// to the Space it shows; `right` shows Space 7 and is active. The deleted
/// "first display that lists it" scan put Space 7 under `left`.
#[test]
fn dump_groups_a_shared_space_under_the_display_that_owns_it() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(8), SpaceId(7));
    displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(8),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
    ]);
    displays[0].is_active = false;
    displays[1].is_active = true;
    world.borrow_mut().displays = displays;
    host.start();

    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    let spaces_on = |display_id: &str| {
        snapshot
            .displays
            .iter()
            .find(|display| display.display_id == display_id)
            .map(|display| {
                display
                    .spaces
                    .iter()
                    .map(|space| space.id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| panic!("no dump for {display_id}"))
    };
    assert_eq!(spaces_on("left"), vec![8]);
    assert_eq!(
        spaces_on("right"),
        vec![7],
        "the display showing Space 7 owns it"
    );
}

/// Two fake displays show one Space each, and `left` also lists a full-screen
/// Space it is not showing. The dump must name the owner, the per-display
/// current Space, the Space kind and the ownership tier, and every window must
/// repeat the same facts.
#[test]
fn dump_reports_two_display_ownership_current_kind_and_live_space() {
    let (mut host, world, _) = host_with_state();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[0].is_active = true;
    displays[0].spaces = Some(vec![
        SpaceInfo {
            id: SpaceId(7),
            kind: SpaceType::UserDesktop,
        },
        SpaceInfo {
            id: SpaceId(9),
            kind: SpaceType::FullscreenApp,
        },
    ]);
    world.borrow_mut().displays = displays;
    host.start();

    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    assert!(snapshot.displays_readable);
    assert!(snapshot.unowned_spaces.is_empty(), "{snapshot:?}");

    let display = |id: &str| {
        snapshot
            .displays
            .iter()
            .find(|display| display.display_id == id)
            .unwrap_or_else(|| panic!("no dump for {id}"))
    };
    fn find_space(display: &slat_ipc::DumpDisplay, id: u64) -> &slat_ipc::DumpSpace {
        display
            .spaces
            .iter()
            .find(|space| space.id == id)
            .unwrap_or_else(|| panic!("no Space #{id} under {}", display.display_id))
    }

    let left = display("left");
    assert_eq!(
        left.spaces.iter().map(|space| space.id).collect::<Vec<_>>(),
        vec![7, 9]
    );
    let seven = find_space(left, 7);
    assert!(seven.current, "left is showing Space 7: {seven:?}");
    assert!(seven.engine_current, "{seven:?}");
    assert_eq!(seven.display_id.as_deref(), Some("left"));
    assert_eq!(seven.kind, Some(slat_ipc::DumpSpaceKind::UserDesktop));
    assert_eq!(seven.owner_rule, Some(slat_ipc::DumpOwnerRule::Showing));

    let fullscreen = find_space(left, 9);
    assert!(!fullscreen.current, "{fullscreen:?}");
    assert!(!fullscreen.engine_current, "{fullscreen:?}");
    assert_eq!(
        fullscreen.kind,
        Some(slat_ipc::DumpSpaceKind::FullscreenApp),
        "the full-screen Space is marked even when it is not current"
    );
    assert_eq!(
        fullscreen.owner_rule,
        Some(slat_ipc::DumpOwnerRule::ListedOnly),
        "no display shows Space 9, so inventory order owns it"
    );

    let right = display("right");
    let eight = find_space(right, 8);
    assert!(eight.current, "right is showing Space 8: {eight:?}");
    assert!(
        !eight.engine_current,
        "the engine's current Space is still 7: {eight:?}"
    );
    assert_eq!(eight.owner_rule, Some(slat_ipc::DumpOwnerRule::Showing));

    let window = seven
        .windows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("window 1 is managed in Space 7");
    assert_eq!(window.space_id, 7);
    assert_eq!(window.display_id.as_deref(), Some("left"));
    assert_eq!(window.owner_rule, Some(slat_ipc::DumpOwnerRule::Showing));
    assert_eq!(
        window.live_spaces,
        Some(vec![7]),
        "a readable live attribution is reported"
    );
}

/// A Known Space the display inventory no longer lists is reported as unowned
/// with its windows, not silently attached to the active display.
#[test]
fn dump_reports_a_known_space_no_display_lists_as_unowned() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let mut displays = side_by_side_displays(SpaceId(77), SpaceId(8));
    displays.truncate(1);
    world.borrow_mut().displays = displays;

    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    let unowned = snapshot
        .unowned_spaces
        .iter()
        .find(|space| space.id == 7)
        .unwrap_or_else(|| panic!("Space 7 is reported as unowned: {snapshot:?}"));
    assert!(unowned.display_id.is_none(), "{unowned:?}");
    assert!(unowned.kind.is_none(), "the kind is unknown, not desktop");
    assert!(unowned.owner_rule.is_none());
    assert!(!unowned.current);
    assert!(
        unowned.windows.iter().any(|window| window.window_id == 1),
        "its windows stay visible under the unowned Space"
    );
    assert!(
        unowned
            .windows
            .iter()
            .all(|window| window.display_id.is_none()),
        "no window claims a guessed display"
    );
}

/// A failed display read is `displays_readable = false`, not an empty machine.
#[test]
fn dump_says_the_display_inventory_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_displays = true;

    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    assert!(!snapshot.displays_readable);
    assert!(snapshot.displays.is_empty());
    assert!(
        snapshot.unowned_spaces.iter().any(|space| space.id == 7),
        "known Spaces survive an unreadable inventory: {snapshot:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.level == slat_platform_api::legacy::DiagnosticLevel::Error
                && event.message == "dump display inventory unreadable"
        }),
        "the dump records why the display list is empty"
    );
}

/// One display's unreadable Space inventory is stated on that display, not
/// rendered as a display that lists no Space.
#[test]
fn dump_marks_a_display_with_an_unreadable_space_inventory() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let mut displays = side_by_side_displays(SpaceId(7), SpaceId(8));
    displays[0].spaces = None;
    world.borrow_mut().displays = displays;

    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    let left = snapshot
        .displays
        .iter()
        .find(|display| display.display_id == "left")
        .unwrap();
    assert!(!left.spaces_readable, "{left:?}");
    let seven = left
        .spaces
        .iter()
        .find(|space| space.id == 7)
        .expect("the known current Space is still reported");
    assert!(
        seven.kind.is_none(),
        "an unreadable inventory cannot claim the Space kind: {seven:?}"
    );
    assert!(
        seven.current,
        "the display still shows Space 7 even when its inventory is unreadable"
    );
}

/// An unreadable Space membership is `unknown`, never a default `yes` or a
/// silent `no`; the dump records one diagnostic for the episode.
#[test]
fn dump_reports_unknown_visibility_when_space_membership_is_unreadable() {
    let (mut host, world, diagnostics) = host_with_state();
    host.start();
    world.borrow_mut().fail_spaces_for = Some(WindowId(1));

    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let window = rows.iter().find(|window| window.window_id == 1).unwrap();
    assert_eq!(window.visible, None, "{window:?}");
    assert_eq!(
        window.live_spaces, None,
        "an unreadable live Space attribution is null, not guessed: {window:?}"
    );
    assert!(
        diagnostics.0.borrow().iter().any(|event| {
            event.level == slat_platform_api::legacy::DiagnosticLevel::Error
                && event.message == "dump window Space membership unreadable"
        }),
        "the dump records why visibility is unknown"
    );
}

#[test]
fn dump_snapshot_marks_parked_windows_with_offscreen_coordinates() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );
    world.borrow_mut().live_read_ids.clear();
    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let parked = rows
        .iter()
        .find(|window| window.window_id == 2)
        .expect("window 2 is parked behind the maximized target");
    assert!(parked.parked, "{parked:?}");
    assert!(
        parked
            .real
            .is_some_and(|frame| frame.x >= display.origin.x + display.size.width - 1.0),
        "the real frame reports its offscreen parking coordinates: {parked:?}"
    );
    assert!(parked.parked_frame.is_some(), "{parked:?}");
    assert!(parked.layout.is_some(), "{parked:?}");
    assert_eq!(world.borrow().live_read_ids, Vec::<WindowId>::new());
}

/// Maximize's enter write invalidates the AX snapshot, so a dump taken right
/// after `entered` would otherwise report the old frame. The dump reads the
/// real frame from WindowServer bounds, which reflect the write immediately.
#[test]
fn dump_reports_the_maximized_frame_from_windowserver_bounds_before_ax_refreshes() {
    let (mut host, world, _) = host_with_state();
    host.start();
    let _ = host.scheduler.take_for_tick();
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    world.borrow_mut().focused_now = Some(WindowId(1));
    world.borrow_mut().focused_window = Some(WindowId(1));
    host.note_focus_event(Some(WindowId(1)));
    let display = host.target_display().unwrap().visible_frame;
    assert_eq!(
        host.execute(EngineCommand::Maximize),
        EngineCommandResult::Maximized {
            outcome: slat_platform_api::legacy::MaximizeOutcome::Entered,
        }
    );

    world.borrow_mut().fail_live_until_snapshot_ensured = true;
    let ensures_before = world.borrow().snapshot_ensures;
    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    let target = snapshot.displays[0].spaces[0]
        .windows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("the maximized target is dumped");
    let expected = slat_platform_api::legacy::maximize_target_rect(
        display,
        host.spaces.config().space_padding,
        host.spaces.config().container_padding,
    );
    let real = target.real.expect("the dump reports the real frame");
    assert!(
        (real.x - expected.origin.x).abs() <= 1.0
            && (real.y - expected.origin.y).abs() <= 1.0
            && (real.width - expected.size.width).abs() <= 2.0
            && (real.height - expected.size.height).abs() <= 2.0,
        "the dump reports the frame the enter write landed, not the stale AX one: {real:?}"
    );
    assert_eq!(
        world.borrow().snapshot_ensures,
        ensures_before,
        "the dump reads WindowServer bounds instead of waiting for an AX generation"
    );
}

#[test]
fn dump_snapshot_identifies_standin_proxies_and_their_real_window() {
    let (mut host, world, _) = host_with_state();
    world.borrow_mut().limits.insert(
        WindowId(1),
        WindowLimits {
            min_width: Some(1_500.0),
            min_height: Some(1_200.0),
            ..WindowLimits::unconstrained()
        },
    );
    host.start();

    host.note_focus_event(Some(WindowId(3)));
    let snapshot = host.dump_snapshot();
    let rows = &snapshot.displays[0].spaces[0].windows;
    let proxied = rows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("window 1 has a stand-in proxy");
    assert!(proxied.standin, "{proxied:?}");
    assert_eq!(proxied.standin_real_window_id, Some(1));
    assert!(proxied.parked, "{proxied:?}");
    assert!(proxied.layout.is_some(), "{proxied:?}");
}

/// A window on a background Space is absent from the on-screen CG enumeration,
/// so the dump must ask WindowServer by id for its live frame instead of
/// falling back to the stale AX snapshot frame.
#[test]
fn dump_reports_background_window_real_bounds_from_window_server() {
    let (mut host, world, _) = host_with_state();
    host.start();
    world
        .borrow_mut()
        .windows
        .iter_mut()
        .find(|live| live.id() == WindowId(1))
        .expect("window 1 exists")
        .window
        .is_on_screen = false;
    host.note_focus_event(Some(WindowId(3)));

    let stale = Rect::new(10.0, 20.0, 300.0, 200.0);
    let live = Rect::new(400.0, 500.0, 640.0, 480.0);
    {
        let mut state = world.borrow_mut();
        state.frames.insert(WindowId(1), stale);
        state.window_server_frames.insert(WindowId(1), live);
        state.cg_inventory_readable = true;
    }

    let snapshot = host.dump_snapshot();
    let space = snapshot
        .displays
        .iter()
        .flat_map(|display| display.spaces.iter())
        .chain(snapshot.unowned_spaces.iter())
        .find(|space| space.id == 7)
        .expect("Space 7 is dumped");
    let window = space
        .windows
        .iter()
        .find(|window| window.window_id == 1)
        .expect("window 1 is managed in Space 7");
    let real = window.real.expect("the dump reports the real frame");
    assert!(
        (real.x - live.origin.x).abs() <= 0.5
            && (real.y - live.origin.y).abs() <= 0.5
            && (real.width - live.size.width).abs() <= 0.5
            && (real.height - live.size.height).abs() <= 0.5,
        "the real frame is the live WindowServer frame, not the stale snapshot: {real:?}"
    );
}
