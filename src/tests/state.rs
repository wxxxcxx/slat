use bevy::ecs::system::RunSystemOnce as _;

use crate::ecs::layout::LayoutStrip;
use crate::ecs::state::QueryStateParams;
use crate::tests::{
    TEST_DISPLAY_HEIGHT, TEST_DISPLAY_ID, TEST_DISPLAY_WIDTH, TEST_WORKSPACE_ID, TestHarness,
};
use spool_shared_types::inspection::{ReadRequest, Report, Resource, Source, Status};
use spool_shared_types::state::StateQueryKind;
use spool_shared_types::state::WindowState as SpoolWindowState;

const FLOAT_SPACE: u64 = TEST_WORKSPACE_ID + 1;

#[test]
fn window_set_distinguishes_visible_spaces_from_the_globally_active_display() {
    use crate::tests::{EXT_DISPLAY_ID, EXT_WORKSPACE_ID};
    let mut harness = TestHarness::new()
        .with_windows(1)
        .with_display(
            EXT_DISPLAY_ID,
            bevy::math::IRect::new(1024, 0, 2944, 1200),
            vec![EXT_WORKSPACE_ID, EXT_WORKSPACE_ID + 1],
        )
        .with_workspace_window(1, EXT_WORKSPACE_ID, |_| {})
        .with_focused_window(0);
    harness.pump_frames(10);
    let set = harness
        .world()
        .run_system_once(|state: QueryStateParams| state.extract_window_set())
        .unwrap();
    assert_eq!(set.current().unwrap().space_id, TEST_WORKSPACE_ID);
    assert!(set.workspace(TEST_WORKSPACE_ID).unwrap().active);
    assert!(set.workspace(EXT_WORKSPACE_ID).unwrap().active);
    assert!(!set.workspace(EXT_WORKSPACE_ID + 1).unwrap().active);
    assert!(
        !set.displays()
            .iter()
            .find(|display| display.id == EXT_DISPLAY_ID)
            .unwrap()
            .active
    );
}

#[test]
fn window_set_current_requires_a_known_native_visibility_observation() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(10);
    harness
        .world()
        .insert_resource(crate::ecs::topology::NativeTopology::default());
    let set = harness
        .world()
        .run_system_once(|state: QueryStateParams| state.extract_window_set())
        .unwrap();
    assert!(set.current().is_none());
    assert!(
        set.workspace(TEST_WORKSPACE_ID).is_some(),
        "unknown visibility does not remove the retained layout"
    );
}

#[test]
fn window_set_uses_observed_display_activity_instead_of_retained_markers() {
    use crate::tests::{EXT_DISPLAY_ID, EXT_WORKSPACE_ID};
    let mut harness = TestHarness::new().with_windows(1).with_display(
        EXT_DISPLAY_ID,
        bevy::math::IRect::new(1024, 0, 2944, 1200),
        vec![EXT_WORKSPACE_ID],
    );
    harness.pump_frames(10);
    let original = layout_snapshot(&mut harness);
    assert_eq!(original.current().unwrap().space_id, TEST_WORKSPACE_ID);
    for (response, expected) in [
        (Err(()), None),
        (Ok(u32::MAX), None),
        (Ok(EXT_DISPLAY_ID), Some(EXT_WORKSPACE_ID)),
    ] {
        harness.mock_state.script_active_display_queries([response]);
        harness
            .world()
            .run_system_once(crate::ecs::topology::gather_initial_topology)
            .unwrap();
        let set = layout_snapshot(&mut harness);
        assert_eq!(set.current().map(|space| space.space_id), expected);
        assert_eq!(
            set.displays()
                .iter()
                .filter(|display| display.active)
                .count(),
            usize::from(expected.is_some())
        );
        assert!(set.workspace(TEST_WORKSPACE_ID).unwrap().active);
        assert!(set.workspace(EXT_WORKSPACE_ID).unwrap().active);
        assert!(set.window(0).unwrap().visible);
        harness
            .world()
            .run_system_once(crate::ecs::topology::gather_initial_topology)
            .unwrap();
        assert_eq!(
            layout_snapshot(&mut harness).current().unwrap().space_id,
            TEST_WORKSPACE_ID
        );
    }
}

fn floating_snapshot_harness(space: u64) -> TestHarness {
    let config = crate::config::Config::try_from(
        r#"{"windows":{"float":{"title":"^Floating$","floating":true}}}"#,
    )
    .unwrap();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_display(
            TEST_DISPLAY_ID,
            bevy::math::IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, FLOAT_SPACE],
        )
        .with_windows(1)
        .with_workspace_window(1, space, |window| window.title = "Floating".into())
        .with_workspace_window(2, space, |window| window.title = "Floating".into());
    harness.pump_frames(10);
    let entity = crate::tests::find_window_entity(1, harness.world());
    assert!(
        harness
            .world()
            .get::<crate::ecs::Floating>(entity)
            .is_some()
    );
    harness
}

fn layout_snapshot(harness: &mut TestHarness) -> spool_shared_types::windowset::WindowSet {
    harness
        .world()
        .run_system_once(|state: QueryStateParams| state.extract_window_set())
        .unwrap()
}

fn assert_query_window_matches_snapshot(harness: &mut TestHarness, id: crate::platform::WinID) {
    let snapshot = layout_snapshot(harness);
    let expected = snapshot.window(id).expect("snapshot window");
    let state = harness
        .world()
        .run_system_once(extract_query_state)
        .unwrap()
        .unwrap();
    let window = state
        .spaces
        .iter()
        .flat_map(|space| &space.windows)
        .find(|window| window.window_id == id)
        .expect("query window");
    assert_eq!(window.visible, expected.visible);
    assert_eq!(window.frame, expected.frame);
    assert_eq!(window.floating, expected.floating);
    assert_eq!(window.focused, expected.focused);
    assert_eq!(
        state
            .on_screen()
            .iter()
            .any(|window| window.window_id == id),
        expected.visible
    );
}

#[test]
fn window_set_includes_floating_windows_on_inactive_spaces() {
    let mut harness = floating_snapshot_harness(FLOAT_SPACE);
    let snapshot = layout_snapshot(&mut harness);
    assert_eq!(
        snapshot.workspace_of(1).map(|space| space.space_id),
        Some(FLOAT_SPACE)
    );
    assert!(snapshot.window(1).unwrap().floating);
    assert!(!snapshot.window(1).unwrap().visible);
    assert!(snapshot.workspace(FLOAT_SPACE).unwrap().columns.is_empty());
    assert_query_window_matches_snapshot(&mut harness, 1);
}

#[test]
fn window_set_does_not_mark_inactive_tiled_windows_visible_from_geometry_alone() {
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            bevy::math::IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_DISPLAY_HEIGHT),
            vec![TEST_WORKSPACE_ID, FLOAT_SPACE],
        )
        .with_windows(1)
        .with_workspace_window(1, FLOAT_SPACE, |_| {});
    harness.pump_frames(10);
    let snapshot = layout_snapshot(&mut harness);
    assert_eq!(snapshot.workspace_of(1).unwrap().space_id, FLOAT_SPACE);
    assert!(!snapshot.window(1).unwrap().visible);
    assert!(snapshot.window(0).unwrap().visible);
    assert_query_window_matches_snapshot(&mut harness, 1);
}

#[test]
fn a_window_in_the_menu_bar_band_still_belongs_to_its_display() {
    // A display's frame is its full native area. A window whose frame sits in
    // the menu-bar band is still on that display and visible there, rather than
    // falling outside every display's frame.
    let band = bevy::math::IRect::new(
        0,
        0,
        TEST_DISPLAY_WIDTH,
        crate::tests::TEST_MENUBAR_HEIGHT - 1,
    );
    let mut harness = TestHarness::new().with_window(0, |data| data.frame = band);
    harness.pump_frames(10);
    let snapshot = layout_snapshot(&mut harness);
    assert!(snapshot.window(0).expect("window").visible);
}

#[test]
fn window_set_keeps_hidden_floating_records_without_marking_them_visible() {
    let mut harness = floating_snapshot_harness(TEST_WORKSPACE_ID);
    let entity = crate::tests::find_window_entity(1, harness.world());
    harness
        .world()
        .entity_mut(entity)
        .insert(crate::ecs::WindowVisibility::Hidden);
    let snapshot = layout_snapshot(&mut harness);
    let window = snapshot.window(1).expect("hidden window is still tracked");
    assert!(window.floating);
    assert!(!window.visible);
    assert_query_window_matches_snapshot(&mut harness, 1);
}

#[test]
fn window_set_keeps_a_floats_retained_space_across_an_ambiguous_scan() {
    let mut harness = floating_snapshot_harness(TEST_WORKSPACE_ID);
    harness.mock_state.script_workspace_membership_queries(
        TEST_WORKSPACE_ID,
        std::iter::repeat_n(Ok(vec![0, 1]), 3),
    );
    harness
        .mock_state
        .script_workspace_membership_queries(FLOAT_SPACE, std::iter::repeat_n(Ok(vec![1]), 3));
    harness.pump_frames(1);
    let snapshot = layout_snapshot(&mut harness);
    assert_eq!(
        snapshot.workspace_of(1).map(|space| space.space_id),
        Some(TEST_WORKSPACE_ID),
        "an ambiguous scan must not move a float away from its retained Space"
    );
    assert!(snapshot.window(0).is_some(), "tiled projection is retained");
}

#[test]
fn window_set_keeps_a_floats_retained_space_across_a_partial_scan() {
    let mut harness = floating_snapshot_harness(TEST_WORKSPACE_ID);
    let entity = crate::tests::find_window_entity(1, harness.world());
    let frame = harness.mock_state.actual_window_frame(1);
    let writes = harness.mock_state.frame_write_attempts(1);
    harness.mock_state.script_workspace_membership_queries(
        TEST_WORKSPACE_ID,
        std::iter::repeat_n(Ok(vec![0, 1]), 3),
    );
    harness
        .mock_state
        .script_workspace_membership_queries(FLOAT_SPACE, std::iter::repeat_n(Err(()), 3));
    harness.pump_frames(1);
    assert_eq!(
        layout_snapshot(&mut harness)
            .workspace_of(1)
            .map(|space| space.space_id),
        Some(TEST_WORKSPACE_ID),
        "a failed scan must not move a float away from its retained Space"
    );
    assert!(
        harness
            .world()
            .get::<crate::manager::Window>(entity)
            .is_some()
    );
    assert!(
        harness
            .world()
            .get::<crate::ecs::Floating>(entity)
            .is_some()
    );
    assert_eq!(harness.mock_state.actual_window_frame(1), frame);
    assert_eq!(harness.mock_state.frame_write_attempts(1), writes);
}

#[test]
fn window_set_places_each_float_once_in_the_tracked_order() {
    let mut harness = floating_snapshot_harness(TEST_WORKSPACE_ID);
    let snapshot = layout_snapshot(&mut harness);
    assert_eq!(
        snapshot.windows().filter(|window| window.id == 1).count(),
        1
    );
    assert_eq!(
        snapshot.windows().filter(|window| window.id == 2).count(),
        1
    );
    assert_eq!(
        snapshot
            .workspace(TEST_WORKSPACE_ID)
            .unwrap()
            .floating
            .iter()
            .map(|window| window.id)
            .collect::<Vec<_>>(),
        vec![1, 2],
        "floats keep the tracked-window order, which placement does not scan to find"
    );
}

#[test]
fn window_set_distinguishes_known_membership_from_unknown_visibility() {
    let mut harness = floating_snapshot_harness(TEST_WORKSPACE_ID);
    harness
        .mock_state
        .script_active_space_queries(TEST_DISPLAY_ID, [Err(())]);
    harness
        .world()
        .run_system_once(crate::ecs::topology::gather_initial_topology)
        .unwrap();
    let snapshot = layout_snapshot(&mut harness);
    assert_eq!(
        snapshot.workspace_of(1).unwrap().space_id,
        TEST_WORKSPACE_ID
    );
    assert!(!snapshot.window(1).unwrap().visible);
    assert!(!snapshot.window(0).unwrap().visible);
    assert_query_window_matches_snapshot(&mut harness, 0);
    assert_query_window_matches_snapshot(&mut harness, 1);
    harness
        .world()
        .run_system_once(crate::ecs::topology::gather_initial_topology)
        .unwrap();
    assert!(layout_snapshot(&mut harness).window(1).unwrap().visible);
    assert_query_window_matches_snapshot(&mut harness, 1);
}

#[test]
fn public_query_places_a_float_from_its_retained_space() {
    for other_members in [Ok(vec![1]), Err(())] {
        let mut harness = floating_snapshot_harness(TEST_WORKSPACE_ID);
        let frame = harness.mock_state.actual_window_frame(1);
        let writes = harness.mock_state.frame_write_attempts(1);
        harness.mock_state.script_workspace_membership_queries(
            TEST_WORKSPACE_ID,
            std::iter::repeat_n(Ok(vec![0, 1]), 3),
        );
        harness.mock_state.script_workspace_membership_queries(
            FLOAT_SPACE,
            std::iter::repeat_n(other_members, 3),
        );
        let query = harness
            .world()
            .run_system_once(extract_query_state)
            .unwrap()
            .unwrap();
        let owners = |window_id| {
            query
                .spaces
                .iter()
                .filter(|space| {
                    space
                        .windows
                        .iter()
                        .any(|window| window.window_id == window_id)
                })
                .map(|space| space.space_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            owners(1),
            vec![TEST_WORKSPACE_ID],
            "a float stays on its retained Space whatever the scan says"
        );
        assert_eq!(owners(0), vec![TEST_WORKSPACE_ID]);
        assert_eq!(harness.mock_state.actual_window_frame(1), frame);
        assert_eq!(harness.mock_state.frame_write_attempts(1), writes);
        assert_query_window_matches_snapshot(&mut harness, 1);
    }
}

#[test]
fn public_query_uses_native_floating_membership_instead_of_a_retained_column() {
    let mut harness = floating_snapshot_harness(FLOAT_SPACE);
    let entity = crate::tests::find_window_entity(1, harness.world());
    let world = harness.world();
    world
        .query::<&mut LayoutStrip>()
        .iter_mut(world)
        .find(|strip| strip.id() == TEST_WORKSPACE_ID)
        .unwrap()
        .append(entity);
    let query = harness
        .world()
        .run_system_once(extract_query_state)
        .unwrap()
        .unwrap();
    let owners = query
        .spaces
        .iter()
        .filter(|space| space.windows.iter().any(|window| window.window_id == 1))
        .map(|space| space.space_id)
        .collect::<Vec<_>>();
    assert_eq!(owners, vec![FLOAT_SPACE]);
}

#[test]
fn window_set_keeps_a_floats_retained_space_with_incomplete_topology() {
    let mut harness = floating_snapshot_harness(TEST_WORKSPACE_ID);
    harness
        .mock_state
        .script_present_display_topology_queries(TEST_DISPLAY_ID, [Err(())]);
    harness
        .world()
        .run_system_once(crate::ecs::topology::gather_initial_topology)
        .unwrap();
    harness
        .mock_state
        .script_workspace_membership_queries(TEST_WORKSPACE_ID, std::iter::repeat_n(Err(()), 3));
    let snapshot = layout_snapshot(&mut harness);
    assert_eq!(
        snapshot.workspace_of(1).map(|space| space.space_id),
        Some(TEST_WORKSPACE_ID),
        "incomplete topology must not move a float away from its retained Space"
    );
    assert!(snapshot.window(0).is_some());
    assert!(
        harness
            .world()
            .resource::<crate::manager::WindowManager>()
            .windows_in_workspace(TEST_WORKSPACE_ID)
            .is_err(),
        "placing a float must not start a membership scan"
    );
}

#[test]
fn window_set_without_floats_does_not_scan_native_memberships() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(5);
    harness
        .mock_state
        .script_workspace_membership_queries(TEST_WORKSPACE_ID, [Err(())]);
    assert!(layout_snapshot(&mut harness).window(0).is_some());
    assert!(
        harness
            .world()
            .resource::<crate::manager::WindowManager>()
            .windows_in_workspace(TEST_WORKSPACE_ID)
            .is_err()
    );
}

/// Systems that tick a window's cached frame or a lifecycle timer re-mark the
/// `Window` component without changing anything the Bar draws. The Bar's
/// projection must not follow that: re-drawing it costs a native membership
/// scan, so an incidental touch would put that scan back on the frame rate.
#[test]
fn incidental_window_mutation_does_not_dirty_the_bar_projection() {
    let mut harness = TestHarness::new().with_windows(2);
    harness.pump_frames(15);
    let dirty = harness
        .world()
        .register_system(crate::ecs::bar_projection_dirty);
    // A system's first run sees everything that already existed as new.
    harness.world().run_system(dirty).unwrap();
    assert!(
        !harness.world().run_system(dirty).unwrap(),
        "an idle world is not a dirty Bar"
    );

    harness
        .world()
        .run_system_once(
            |mut windows: bevy::prelude::Query<&mut crate::manager::Window>| {
                for mut window in &mut windows {
                    // Any `Mut<Window>` deref re-marks the component.
                    let _ = &mut *window;
                }
            },
        )
        .unwrap();
    assert!(
        !harness.world().run_system(dirty).unwrap(),
        "touching a Window component is not a Bar change"
    );

    let entity = crate::tests::find_window_entity(0, harness.world());
    harness
        .world()
        .entity_mut(entity)
        .insert(crate::ecs::WindowVisibility::Hidden);
    assert!(
        harness.world().run_system(dirty).unwrap(),
        "hiding a window the Bar lists is a Bar change"
    );
}

#[test]
fn query_tokens_only_expose_v3_native_space_contract() {
    assert_eq!(StateQueryKind::tokens(), "state, spaces, active, on-screen");
    assert!(StateQueryKind::parse("virtual-workspaces").is_none());
}

#[test]
fn query_state_preserves_layout_column_order() {
    let mut harness = TestHarness::new().with_windows(3);
    harness.pump_frames(15);

    let mut strips = harness.world().query::<&mut LayoutStrip>();
    strips
        .single_mut(harness.world())
        .expect("one layout strip")
        .swap(0, 1);
    harness.pump_frames(2);

    let state = harness
        .world()
        .run_system_once(extract_query_state)
        .expect("extract query state system")
        .expect("extract query state");
    let window_ids = state.spaces[0]
        .windows
        .iter()
        .map(|window| window.window_id)
        .collect::<Vec<_>>();
    assert_eq!(window_ids, vec![1, 0, 2]);
}

#[test]
fn query_state_uses_the_ecs_projection_when_platform_topology_is_temporarily_unavailable() {
    let mut harness = TestHarness::new().with_windows(1);
    harness.pump_frames(15);
    harness
        .mock_state
        .script_present_display_topology_queries(TEST_DISPLAY_ID, [Err(())]);
    harness
        .mock_state
        .script_active_space_queries(TEST_DISPLAY_ID, [Err(())]);

    let state = harness
        .world()
        .run_system_once(extract_query_state)
        .expect("extract query state system")
        .expect("extract query state");

    assert_eq!(state.displays.len(), 1);
    assert_eq!(state.displays[0].visible_space_id, Some(TEST_WORKSPACE_ID));
    assert_eq!(state.spaces.len(), 1);
    assert_eq!(state.spaces[0].space_id, TEST_WORKSPACE_ID);
    assert_eq!(state.spaces[0].windows.len(), 1);
}

fn extract_query_state(
    params: QueryStateParams,
) -> crate::errors::Result<crate::ecs::state::SpoolQueryState> {
    params.extract()
}

fn set_observed_frame(
    harness: &mut TestHarness,
    window_id: crate::platform::WinID,
    frame: bevy::math::IRect,
) {
    let entity = crate::tests::find_window_entity(window_id, harness.world());
    harness
        .world()
        .entity_mut(entity)
        .insert(crate::ecs::ObservedWindowFrame(frame));
}

fn query_window_state(harness: &mut TestHarness, window_id: i32) -> SpoolWindowState {
    let state = harness
        .world()
        .run_system_once(extract_query_state)
        .unwrap()
        .unwrap();
    state
        .spaces
        .iter()
        .flat_map(|space| space.windows.iter())
        .find(|window| window.window_id == window_id)
        .cloned()
        .expect("the window appears in the query state")
}

fn window_detail(harness: &mut TestHarness, window_id: u64, show: &[&str]) -> Report {
    let mut request = ReadRequest::detail(Resource::Window, Source::Spool, Some(window_id));
    request.show = show.iter().map(|path| (*path).to_string()).collect();
    harness
        .world()
        .run_system_once_with(crate::inspection::spool::collect, request)
        .unwrap()
}

/// The geometric leaf and the on-screen gate come from one maximum-overlap
/// computation, and they sit next to the membership leaf in the same row.
#[test]
fn cross_display_window_reports_geometric_and_membership_attribution_side_by_side() {
    use crate::tests::{EXT_DISPLAY_ID, EXT_WORKSPACE_ID};

    let mut harness = TestHarness::new().with_window(1, |_| {}).with_display(
        EXT_DISPLAY_ID,
        bevy::math::IRect::new(1024, 0, 2944, 1200),
        vec![EXT_WORKSPACE_ID],
    );
    harness.pump_frames(10);

    // The window is a member of the first display's Space, but its observed
    // frame sits entirely on the extended display.
    set_observed_frame(
        &mut harness,
        1,
        bevy::math::IRect::new(1500, 100, 2000, 500),
    );

    let state = query_window_state(&mut harness, 1);
    assert_eq!(state.display_id, Some(EXT_DISPLAY_ID));
    assert!(state.visible);

    let report = window_detail(
        &mut harness,
        1,
        &["state.display_id", "state.on_screen", "layout"],
    );
    assert_eq!(report.data["state"]["display_id"], EXT_DISPLAY_ID);
    assert_eq!(report.data["state"]["on_screen"], true);
    assert_eq!(report.data["layout"]["display_id"], TEST_DISPLAY_ID);
}

/// Equal overlap areas resolve to the smallest display id, and the two Boolean
/// surfaces follow the winner's width.
#[test]
fn equal_area_overlap_tie_resolves_to_the_smallest_id_on_both_surfaces() {
    use crate::tests::{EXT_DISPLAY_ID, EXT_WORKSPACE_ID};

    let mut harness = TestHarness::new()
        .with_window(1, |_| {})
        .with_display(
            TEST_DISPLAY_ID,
            bevy::math::IRect::new(1000, 0, 2000, 300),
            vec![TEST_WORKSPACE_ID],
        )
        .with_display(
            EXT_DISPLAY_ID,
            bevy::math::IRect::new(0, 0, 1000, 100),
            vec![EXT_WORKSPACE_ID],
        );
    harness.pump_frames(10);

    // Positive control: the gate is open, and a member window well inside the
    // first display is on screen.
    set_observed_frame(&mut harness, 1, bevy::math::IRect::new(1200, 0, 1500, 200));
    assert_eq!(
        query_window_state(&mut harness, 1).display_id,
        Some(TEST_DISPLAY_ID)
    );
    assert!(query_window_state(&mut harness, 1).visible);
    assert_eq!(
        window_detail(&mut harness, 1, &["state.on_screen"]).data["state"]["on_screen"],
        true
    );

    // Tie: both screens overlap 1500 points, widths 5 and 15. The smallest id
    // wins, so the winning width is exactly the sliver and neither surface
    // reports the window on screen.
    set_observed_frame(&mut harness, 1, bevy::math::IRect::new(985, 0, 1005, 400));
    let state = query_window_state(&mut harness, 1);
    assert_eq!(state.display_id, Some(TEST_DISPLAY_ID));
    assert!(!state.visible);
    let report = window_detail(&mut harness, 1, &["state.display_id", "state.on_screen"]);
    assert_eq!(report.data["state"]["display_id"], TEST_DISPLAY_ID);
    assert_eq!(report.data["state"]["on_screen"], false);
}

/// A window wholly off every display has no geometric attribution at all,
/// while its membership row is untouched.
#[test]
fn an_off_screen_window_reports_no_geometric_display_on_either_surface() {
    let mut harness = TestHarness::new().with_window(1, |_| {});
    harness.pump_frames(10);
    set_observed_frame(
        &mut harness,
        1,
        bevy::math::IRect::new(5000, 5000, 5100, 5100),
    );

    let state = query_window_state(&mut harness, 1);
    assert_eq!(state.display_id, None);
    assert!(!state.visible);

    let report = window_detail(&mut harness, 1, &["state.display_id", "state.on_screen"]);
    assert!(report.data["state"]["display_id"].is_null());
    assert_eq!(report.data["state"]["on_screen"], false);
}

/// A window sitting entirely inside the menu-bar band is still on its display:
/// attribution compares against the full screen area, not the usable viewport.
#[test]
fn a_window_inside_the_menu_bar_band_attributes_to_its_display_on_both_surfaces() {
    use crate::tests::TEST_MENUBAR_HEIGHT;

    let mut harness = TestHarness::new().with_window(1, |_| {});
    harness.pump_frames(10);
    let band = bevy::math::IRect::new(0, 0, TEST_DISPLAY_WIDTH, TEST_MENUBAR_HEIGHT - 1);
    set_observed_frame(&mut harness, 1, band);

    let state = query_window_state(&mut harness, 1);
    assert_eq!(state.display_id, Some(TEST_DISPLAY_ID));
    assert!(state.visible);

    let report = window_detail(&mut harness, 1, &["state.display_id", "state.on_screen"]);
    assert_eq!(report.data["state"]["display_id"], TEST_DISPLAY_ID);
    assert_eq!(report.data["state"]["on_screen"], true);
}

/// Exactly a sliver of overlap is not more than a sliver: both Boolean
/// surfaces report the window off screen while the id is still reported.
#[test]
fn exactly_a_sliver_of_overlap_is_not_on_screen_on_either_surface() {
    let mut harness = TestHarness::new().with_window(1, |_| {});
    harness.pump_frames(10);
    // Overlap with the default display is exactly the sliver width (5).
    set_observed_frame(&mut harness, 1, bevy::math::IRect::new(-100, 0, 5, 100));

    let state = query_window_state(&mut harness, 1);
    assert_eq!(state.display_id, Some(TEST_DISPLAY_ID));
    assert!(!state.visible);

    let report = window_detail(&mut harness, 1, &["state.display_id", "state.on_screen"]);
    assert_eq!(report.data["state"]["display_id"], TEST_DISPLAY_ID);
    assert_eq!(report.data["state"]["on_screen"], false);
}

/// Without an observed frame the geometric leaf is `not_recorded` on both
/// surfaces, and the inspection report names the missing leaf.
#[test]
fn a_window_without_an_observed_frame_reports_not_recorded_geometry() {
    let mut harness = TestHarness::new().with_window(1, |_| {});
    harness.pump_frames(10);
    let entity = crate::tests::find_window_entity(1, harness.world());
    harness
        .world()
        .entity_mut(entity)
        .remove::<crate::ecs::ObservedWindowFrame>();

    let state = query_window_state(&mut harness, 1);
    assert_eq!(state.display_id, None);
    assert!(!state.visible);

    let report = window_detail(&mut harness, 1, &["state.display_id", "state.on_screen"]);
    assert_eq!(report.data["state"]["display_id"]["status"], "not_recorded");
    assert_eq!(report.data["state"]["on_screen"]["status"], "not_recorded");
    assert!(report.issues.iter().any(|issue| {
        issue.code == "not_recorded"
            && issue
                .target
                .as_deref()
                .is_some_and(|target| target.ends_with("state.display_id"))
    }));
}

/// The state document's `WindowState.visible` is geometric on-screen
/// visibility (the window not minimized/hidden/parked, the native Space
/// observed visible, *and* more than a sliver showing); the inspection window
/// row reports only the row's presence under `state.present` (not
/// minimized/hidden/parked), with the geometric answer in `state.on_screen`. A
/// window that is neither hidden nor parked but shows only a sliver is the case
/// that separates them.
#[test]
fn window_present_field_is_presence_not_the_state_visible_predicate() {
    let mut harness = TestHarness::new().with_window(1, |_| {});
    harness.pump_frames(10);

    // Positive control: a frame well inside the visible Space is on screen in
    // both senses, so the two surfaces agree here.
    set_observed_frame(&mut harness, 1, bevy::math::IRect::new(100, 100, 500, 500));
    assert!(
        query_window_state(&mut harness, 1).visible,
        "state document visible requires Space visible and more than a sliver"
    );
    let report = window_detail(&mut harness, 1, &["state"]);
    assert_eq!(report.data["state"]["present"], true);
    assert_eq!(report.data["state"]["visible"], serde_json::Value::Null);
    assert_eq!(report.data["state"]["on_screen"], true);

    // Exactly a sliver of overlap: the state document's geometric predicate is
    // false, but the inspection row is present and neither hidden nor parked,
    // so its `state.present` stays true while the geometry lives in `on_screen`.
    set_observed_frame(&mut harness, 1, bevy::math::IRect::new(-100, 0, 5, 100));
    assert!(
        !query_window_state(&mut harness, 1).visible,
        "state document visible is the geometric on-screen predicate"
    );
    let report = window_detail(&mut harness, 1, &["state"]);
    assert_eq!(
        report.data["state"]["present"], true,
        "inspection present is presence: not hidden and not parked"
    );
    assert_eq!(
        report.data["state"]["on_screen"], false,
        "inspection carries geometric visibility in on_screen"
    );

    // Hidden: presence fails too, so the inspection `present` reads false and
    // the geometry stays false. (The state document drops a hidden tiled window
    // from its Space rows entirely, a separate behavior, so only the inspection
    // surface is asserted here.)
    let entity = crate::tests::find_window_entity(1, harness.world());
    harness
        .world()
        .entity_mut(entity)
        .insert(crate::ecs::WindowVisibility::Hidden);
    let report = window_detail(&mut harness, 1, &["state"]);
    assert_eq!(
        report.data["state"]["present"], false,
        "a hidden window is not present"
    );
    assert_eq!(report.data["state"]["on_screen"], false);

    // The presence leaf is selectable under its new name, and the old
    // `state.visible` selection is refused for a window/Spool read rather than
    // silently answering a differently-named predicate.
    assert_eq!(
        window_detail(&mut harness, 1, &["state.present"]).status,
        Status::Complete,
        "the renamed presence leaf must be selectable"
    );
    let refused = window_detail(&mut harness, 1, &["state.visible"]);
    assert_eq!(refused.status, Status::Failed);
    assert_eq!(refused.issues[0].code, "invalid_request");
}
