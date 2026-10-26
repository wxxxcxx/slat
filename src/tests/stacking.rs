use super::{TestHarness, find_window_entity};
use crate::ecs::layout::LayoutStrip;
use crate::ecs::{Floating, MissionControlActive, RaiseWindow};
use crate::events::Event;
use crate::platform::WorkspaceId;
use bevy::prelude::Entity;

const OTHER_SPACE: WorkspaceId = super::TEST_WORKSPACE_ID + 1;

fn tabs_stacking_fixture() -> (TestHarness, Vec<Entity>) {
    let mut harness = TestHarness::new();
    for id in 0..3 {
        harness = harness.with_window(id, |window| {
            window.native_size_range = Some(crate::manager::WindowSizeRangeObservation::Bounded(
                crate::manager::WindowSizeRange {
                    min: crate::manager::Size::new(100, 300),
                    max: crate::manager::Size::new(400, 1000),
                },
            ));
        });
    }
    harness = harness.with_focused_window(0);
    harness.pump_frames(20);
    let entities = (0..3)
        .map(|id| find_window_entity(id, harness.world()))
        .collect::<Vec<_>>();
    let strip_entity = {
        let world = harness.world();
        let (entity, mut strip) = world
            .query::<(Entity, &mut LayoutStrip)>()
            .iter_mut(world)
            .find(|(_, strip)| strip.contains(entities[0]))
            .expect("window 0 belongs to a strip");
        strip.stack(entities[1]).unwrap();
        strip.stack(entities[2]).unwrap();
        entity
    };
    *harness
        .world()
        .resource_mut::<crate::ecs::tabs_runtime::TabsRuntimeMode>() =
        crate::ecs::tabs_runtime::TabsRuntimeMode::Enabled;
    harness.mock_state.focus_window(0);
    harness.pump_frames(20);
    assert!(
        harness
            .world()
            .get::<crate::ecs::tabs_runtime::TabsOwned>(entities[0])
            .is_some()
    );
    let _ = strip_entity;
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();
    (harness, entities)
}

#[test]
fn automatic_tabs_stacking_never_raises_owned_items_without_a_grant() {
    let (mut harness, _entities) = tabs_stacking_fixture();
    harness.mock_state.focus_window(1);
    harness.pump_frames(20);
    assert!(
        harness.mock_state.take_raise_requests().is_empty(),
        "ordinary confirmed focus must not raise Tabs-owned windows"
    );
}

#[test]
fn direct_tabs_raise_requires_the_exact_tabs_grant() {
    let (mut harness, entities) = tabs_stacking_fixture();
    for (entity, with_strip) in [
        (entities[0], true),
        (entities[1], true),
        (entities[2], false),
    ] {
        harness.world().trigger(RaiseWindow { entity, with_strip });
        assert!(
            harness.mock_state.take_raise_requests().is_empty(),
            "ordinary direct raise must exclude every Tabs-owned item"
        );
    }
}

#[test]
fn native_correct_edge_overlap_does_not_raise_background_finder() {
    use bevy::math::IRect;
    let mut harness = TestHarness::new().with_windows(3).with_focused_window(1);
    harness.pump_frames(30);
    // Browser sliver overlaps left Finder by five pixels; right Finder is disjoint.
    let frames = [
        IRect::new(-400, 34, 9, 700),
        IRect::new(4, 34, 500, 700),
        IRect::new(500, 34, 1000, 700),
    ];
    for id in [2, 1, 2, 1] {
        harness.mock_state.focus_window(id);
        harness.pump_frames(30);
        for (window_id, frame) in (0..3).zip(frames) {
            let entity = find_window_entity(window_id, harness.world());
            harness
                .world()
                .entity_mut(entity)
                .insert(crate::ecs::ObservedWindowFrame(frame));
            harness
                .mock_state
                .update_window(window_id, |window| window.frame = frame);
        }
        harness.mock_state.set_window_order_in_session(
            [id, 3 - id, 0]
                .into_iter()
                .map(|id| (id, super::TEST_PROCESS_ID))
                .collect(),
        );
        harness.world().resource_mut::<MissionControlActive>().0 = true;
        harness.pump_frames(1);
        harness.world().resource_mut::<MissionControlActive>().0 = false;
        harness.mock_state.take_raise_requests();
        harness.pump_frames(1);
        assert!(
            harness.mock_state.take_raise_requests().is_empty(),
            "correct native occlusion must not raise the other Finder through a browser sliver"
        );
    }
}

#[test]
fn switching_nonoverlapping_windows_does_not_raise_the_previous_window() {
    let mut harness = TestHarness::new().with_windows(2).with_focused_window(0);
    harness.pump_frames(30);
    harness.mock_state.take_raise_requests();
    for id in [1, 0, 1, 0] {
        harness.mock_state.focus_window(id);
        harness.pump_frames(20);
        assert!(
            harness.mock_state.take_raise_requests().is_empty(),
            "native focus already selected the window; no occlusion requires an AXRaise sweep"
        );
    }
}

#[test]
fn background_ax_focus_events_do_not_restart_tiled_stacking() {
    let mut harness = TestHarness::new().with_windows(3).with_focused_window(2);
    harness.pump_frames(30);
    let pid = super::TEST_PROCESS_ID + 1;
    harness
        .mock_state
        .spawn_app(pid, "background.test", "Background");
    harness.mock_state.update_app(pid, |app| {
        app.is_frontmost = false;
        app.focused_window_id = Some(99);
    });
    let app = harness.mock_state.create_application(pid);
    harness.world().spawn(app);
    harness.mock_state.take_raise_requests();
    let focused = find_window_entity(2, harness.world());
    for _ in 0..10 {
        harness
            .world()
            .write_message(Event::FocusRevalidationRequested {
                pid,
                source: crate::events::FocusSource::AccessibilityUiElement,
            });
        harness.pump_frames(2);
        assert!(
            harness
                .world()
                .get::<crate::ecs::FocusedMarker>(focused)
                .is_some(),
            "background app-local focus must not invalidate global focus"
        );
    }
    assert!(
        harness.mock_state.take_raise_requests().is_empty(),
        "background AX notifications must not repeat tiled raises"
    );
}

#[test]
fn confirmed_tiled_focus_repairs_overlapping_columns_from_far_to_near() {
    let mut harness = TestHarness::new().with_windows(5).with_focused_window(0);
    harness.pump_frames(20);
    harness.mock_state.take_raise_requests();
    harness.mock_state.focus_window(2);
    harness.pump_frames(20);
    assert_eq!(harness.mock_state.take_raise_requests(), vec![4, 3, 2]);
    harness.pump_frames(20);
    assert!(harness.mock_state.take_raise_requests().is_empty());
}

#[test]
fn tiled_raise_does_not_select_a_dormant_native_identity() {
    let mut harness = TestHarness::new().with_windows(3).with_focused_window(2);
    harness.pump_frames(30);
    harness
        .mock_state
        .update_window(0, |window| window.represented_window_id = Some(1));
    harness.mock_state.take_raise_requests();
    let entity = find_window_entity(2, harness.world());
    harness.world().trigger(RaiseWindow {
        entity,
        with_strip: true,
    });
    assert_eq!(
        harness.mock_state.take_raise_requests(),
        vec![1, 2],
        "raising a stale native root can select its tab and reenter the focus loop"
    );
}

#[test]
fn raising_tiled_layer_includes_edge_slivers_in_distance_order() {
    use bevy::math::{IRect, IVec2};
    let mut harness = TestHarness::new().with_windows(5).with_focused_window(2);
    harness.pump_frames(20);
    let frames = [
        IRect::new(-391, 20, 9, 720),
        IRect::new(-391, 20, 9, 720),
        IRect::new(200, 20, 600, 720),
        IRect::new(1015, 20, 1415, 720),
        IRect::new(1015, 20, 1415, 720),
    ];
    for (id, frame) in (0..5).zip(frames) {
        let entity = find_window_entity(id, harness.world());
        harness
            .world()
            .entity_mut(entity)
            .insert(crate::ecs::ObservedWindowFrame(frame));
        harness
            .mock_state
            .update_window(id, |window| window.frame = frame);
    }
    harness.mock_state.take_raise_requests();
    let entity = find_window_entity(2, harness.world());
    harness.world().trigger(RaiseWindow {
        entity,
        with_strip: true,
    });
    let order = harness.mock_state.take_raise_requests();
    assert_eq!(order, vec![0, 4, 1, 3, 2]);
    let hit = |point| {
        order.iter().rev().copied().find(|&id| {
            harness
                .mock_state
                .actual_window_frame(id)
                .is_some_and(|frame| frame.contains(point))
        })
    };
    assert_eq!(hit(IVec2::new(4, 200)), Some(1));
    assert_eq!(hit(IVec2::new(1020, 200)), Some(3));
}

#[test]
fn layout_reordering_updates_stacking_without_a_focus_change() {
    let mut harness = TestHarness::new().with_windows(5).with_focused_window(2);
    harness.pump_frames(20);
    harness.mock_state.take_raise_requests();
    let mut strips = harness.world().query::<&mut LayoutStrip>();
    strips.single_mut(harness.world()).unwrap().swap(0, 4);
    harness.pump_frames(20);
    assert_eq!(harness.mock_state.take_raise_requests(), vec![0, 3, 2]);
}

#[test]
fn completed_focus_does_not_disable_stacking() {
    let mut harness = TestHarness::new().with_windows(5).with_focused_window(2);
    harness.pump_frames(20);
    harness.world().write_message(Event::action_requested(
        crate::commands::Action::FocusWindow { window_id: 2 },
    ));
    harness.pump_frames(20);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .activation_diagnostics()["activation"]["outcome"],
        "confirmed"
    );
    harness.mock_state.take_raise_requests();
    let mut strips = harness.world().query::<&mut LayoutStrip>();
    strips.single_mut(harness.world()).unwrap().swap(0, 4);
    harness.pump_frames(20);
    assert_eq!(harness.mock_state.take_raise_requests(), vec![0, 3, 2]);
}

#[test]
fn duplicate_and_stale_focus_notifications_do_not_repeat_stacking() {
    let mut harness = TestHarness::new().with_windows(5).with_focused_window(2);
    harness.pump_frames(20);
    harness.mock_state.take_raise_requests();
    for _ in 0..5 {
        harness.world().write_message(Event::window_focused(0));
        harness.world().write_message(Event::window_focused(2));
        harness.pump_frames(2);
    }
    assert!(harness.mock_state.take_raise_requests().is_empty());
    let focused = find_window_entity(2, harness.world());
    assert!(
        harness
            .world()
            .get::<crate::ecs::FocusedMarker>(focused)
            .is_some()
    );
}

#[test]
fn tiled_stacking_excludes_floating_minimized_unavailable_and_moving_windows() {
    let mut harness = TestHarness::new().with_windows(7).with_focused_window(0);
    harness.pump_frames(20);
    harness.mock_state.os_minimize_window(1, true);
    harness.mock_state.os_withdraw_window(2);
    harness.world().write_message(Event::SpaceChanged);
    harness.pump_frames(5);
    let floating = find_window_entity(3, harness.world());
    harness.world().entity_mut(floating).insert(Floating);
    let moving = find_window_entity(4, harness.world());
    harness
        .world()
        .entity_mut(moving)
        .insert(crate::ecs::native_space::NativeMoveOwner);
    harness.mock_state.take_raise_requests();
    let entity = find_window_entity(0, harness.world());
    harness.world().trigger(RaiseWindow {
        entity,
        with_strip: true,
    });
    assert_eq!(harness.mock_state.take_raise_requests(), vec![6, 5, 0]);
}

#[test]
fn floating_focus_leaves_the_tiled_layer_alone() {
    use crate::config::{MainOptions, WindowParams};
    let mut rule = WindowParams::new("^Window 4$", None);
    rule.floating = Some(true);
    let mut harness = TestHarness::new()
        .with_config((MainOptions::default(), vec![rule]).into())
        .with_windows(5)
        .with_focused_window(2);
    harness.pump_frames(20);
    harness.mock_state.take_raise_requests();
    harness.mock_state.focus_window(4);
    harness.pump_frames(20);
    assert!(harness.mock_state.take_raise_requests().is_empty());
    let mut strips = harness.world().query::<&mut LayoutStrip>();
    strips.single_mut(harness.world()).unwrap().swap(0, 3);
    harness.pump_frames(20);
    assert!(harness.mock_state.take_raise_requests().is_empty());
}

#[test]
fn mission_control_defers_stacking_until_it_closes() {
    let mut harness = TestHarness::new().with_windows(5).with_focused_window(2);
    harness.pump_frames(20);
    harness.mock_state.take_raise_requests();
    harness.world().resource_mut::<MissionControlActive>().0 = true;
    let mut strips = harness.world().query::<&mut LayoutStrip>();
    strips.single_mut(harness.world()).unwrap().swap(0, 4);
    harness.pump_frames(5);
    assert!(harness.mock_state.take_raise_requests().is_empty());
    harness.world().resource_mut::<MissionControlActive>().0 = false;
    harness.pump_frames(20);
    assert_eq!(harness.mock_state.take_raise_requests(), vec![0, 3, 2]);
}

#[test]
fn stacking_never_raises_another_spaces_windows() {
    use super::{TEST_DISPLAY_ID, TEST_WORKSPACE_ID};
    use bevy::math::IRect;
    let mut harness = TestHarness::new()
        .with_display(
            TEST_DISPLAY_ID,
            IRect::new(0, 0, 1024, 768),
            vec![TEST_WORKSPACE_ID, 99],
        )
        .with_windows(5)
        .with_workspace_window(99, 99, |_| {})
        .with_focused_window(2);
    harness.pump_frames(20);
    harness.mock_state.take_raise_requests();
    let entity = find_window_entity(2, harness.world());
    harness.world().trigger(RaiseWindow {
        entity,
        with_strip: true,
    });
    assert_eq!(
        harness.mock_state.take_raise_requests(),
        vec![0, 4, 1, 3, 2]
    );
}

#[test]
fn changing_focus_updates_both_edge_priorities_without_focus_requests() {
    // Preserve this test's explicit two-edge-overlap geometry independently
    // of the default inherited column width.
    let config: crate::config::Config = (
        crate::config::MainOptions {
            preset_column_widths: vec![400.0 / f64::from(super::TEST_DISPLAY_WIDTH)],
            ..Default::default()
        },
        vec![],
    )
        .into();
    let mut harness = TestHarness::new()
        .with_config(config)
        .with_windows(5)
        .with_focused_window(2);
    harness.pump_frames(20);
    // Focusing 3 first exposes the old right-edge overlap, then scrolling
    // exposes the new left-edge overlap. Neither pass raises isolated panes.
    for (target, expected) in [(1, vec![4, 3, 2, 1]), (3, vec![2, 4, 3, 0, 1, 4, 3])] {
        harness.mock_state.take_raise_requests();
        harness.mock_state.take_focus_requests();
        harness.mock_state.focus_window(target);
        harness.pump_frames(20);
        assert_eq!(harness.mock_state.take_raise_requests(), expected);
        assert!(harness.mock_state.take_focus_requests().is_empty());
        harness.pump_frames(20);
        assert!(harness.mock_state.take_raise_requests().is_empty());
    }
}

/// A request parked in one Space must not hold back another Space's automatic
/// z-order derivation. The scenario is a window the user minimized (or that
/// lost its AX surface) in Space A while the active Space is B: B's windows
/// still need their occlusion order repaired.
///
/// `Blocked` has no timer, so before this was scoped the hold lasted until the
/// withdrawn window was restored or destroyed — a permanent suppression for the
/// rest of the session in the worst case.
#[test]
fn a_request_parked_in_another_space_does_not_disable_stacking() {
    use crate::ecs::SpawnCommandsExt as _;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::math::IRect;
    use bevy::prelude::{Commands, Entity};

    let display = super::TEST_DISPLAY_ID;
    let width = super::TEST_DISPLAY_WIDTH;
    let height = super::TEST_DISPLAY_HEIGHT;
    let source = super::TEST_WORKSPACE_ID;
    let mut harness = TestHarness::new()
        .with_display(
            display,
            IRect::new(0, 0, width, height),
            vec![source, OTHER_SPACE],
        )
        .with_windows(5)
        .with_workspace_window(9, OTHER_SPACE, |_| {})
        .with_focused_window(2);
    harness.pump_frames(30);
    harness.mock_state.take_raise_requests();

    // A window in the other Space loses its AX surface and parks a request
    // there, so the coordinator holds an awaited request for that Space.
    let other = find_window_entity(9, harness.world());
    harness.mock_state.os_withdraw_window(9);
    harness.pump_frames(20);
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.focus_entity(other, true);
        })
        .unwrap();
    harness.pump_frames(5);
    assert_eq!(
        harness
            .world()
            .resource::<crate::ecs::focus::FocusCoordinator>()
            .activation_diagnostics()["activation"]["blocker"],
        "window_unavailable",
        "the other Space must be holding an awaited, blocked request"
    );
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();

    // Reorder the active Space's strip: its own z-order must still be derived.
    {
        let entity = {
            let world = harness.world();
            world
                .query::<(Entity, &LayoutStrip)>()
                .iter(world)
                .find(|(_, strip)| strip.id() == source)
                .map(|(entity, _)| entity)
                .unwrap()
        };
        harness
            .world()
            .get_mut::<LayoutStrip>(entity)
            .unwrap()
            .swap(0, 4);
    }
    harness.pump_frames(20);
    assert_eq!(
        harness.mock_state.take_raise_requests(),
        vec![0, 3, 2],
        "another Space's awaited request must not suppress this Space's z-order"
    );
}

/// The control for the test above: the Space-scoped gate still suppresses. A
/// request parked in the ACTIVE Space does hold back that Space's z-order,
/// which is the whole reason the gate exists.
#[test]
fn a_request_parked_in_the_active_space_still_holds_back_its_stacking() {
    use crate::ecs::SpawnCommandsExt as _;
    use bevy::ecs::system::RunSystemOnce as _;
    use bevy::math::IRect;
    use bevy::prelude::{Commands, Entity};

    let display = super::TEST_DISPLAY_ID;
    let width = super::TEST_DISPLAY_WIDTH;
    let height = super::TEST_DISPLAY_HEIGHT;
    let active = super::TEST_WORKSPACE_ID;
    let mut harness = TestHarness::new()
        .with_display(
            display,
            IRect::new(0, 0, width, height),
            vec![active, OTHER_SPACE],
        )
        .with_windows(5)
        .with_workspace_window(9, OTHER_SPACE, |_| {})
        .with_focused_window(2);
    harness.pump_frames(30);
    harness.mock_state.take_raise_requests();

    // The awaited request belongs to the ACTIVE Space this time.
    let target = find_window_entity(0, harness.world());
    harness.mock_state.os_withdraw_window(0);
    harness.pump_frames(20);
    harness
        .world()
        .run_system_once(move |mut commands: Commands| {
            commands.focus_entity(target, true);
        })
        .unwrap();
    harness.pump_frames(5);
    harness.mock_state.take_focus_requests();
    harness.mock_state.take_raise_requests();

    {
        let entity = {
            let world = harness.world();
            world
                .query::<(Entity, &LayoutStrip)>()
                .iter(world)
                .find(|(_, strip)| strip.id() == active)
                .map(|(entity, _)| entity)
                .unwrap()
        };
        harness
            .world()
            .get_mut::<LayoutStrip>(entity)
            .unwrap()
            .swap(0, 4);
    }
    harness.pump_frames(20);
    assert!(
        harness.mock_state.take_raise_requests().is_empty(),
        "an awaited request in the active Space must still hold back its z-order"
    );
}
